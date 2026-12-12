//! One page of the agent's browser: where it goes, what it shows, and what is done on it.
//!
//! A page is shown to the agent as text with its controls marked `[#n kind: name]`, and
//! acted on by those numbers. Every address the page asks for passes the guard first, the
//! page's own requests included: an address on this machine or the local network is refused
//! unless the installation allows it, and a page outside the workspace's sites is not
//! opened.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use otake_core::{Error, Result};
use serde_json::{json, Value};

use super::cdp::Cdp;
use super::engine::{self, BrowserSection};

const LOOK: &str = include_str!("look.js");
/// How long a page may take to load after it was asked for or acted on.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Characters of a page shown at once.
pub const PART: usize = 5000;
/// The tallest picture of a whole page, in CSS pixels.
const WHOLE_MAX: f64 = 8000.0;

/// Where a page may go.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    /// The sites of the workspace: exact hosts or `*.example.com`. Empty: any public site.
    pub sites: Vec<String>,
    /// Whether this machine and the local network may be reached.
    pub private_network: bool,
}

/// What a page shows.
#[derive(Debug, Clone)]
pub struct Seen {
    pub title: String,
    pub url: String,
    /// Its text with the controls marked, cut to the part asked for.
    pub text: String,
    /// The part shown, from 1, and how many there are.
    pub part: usize,
    pub parts: usize,
    /// What the guard refused since the page was last looked at.
    pub refused: Vec<String>,
}

/// An address that is on this machine or a network only this machine sees.
fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                // Carrier-grade NAT, which overlay networks use too.
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => private(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || (first & 0xfe00) == 0xfc00
                    || (first & 0xffc0) == 0xfe80
            }
        },
    }
}

impl Rules {
    /// Whether `url` may be asked for. `document` is a page being opened, the rest is what a
    /// page loads. `Err` says why not, in words for the agent.
    async fn allow(&self, url: &str, document: bool) -> std::result::Result<(), String> {
        let Ok(parsed) = url::Url::parse(url) else {
            return Err(format!("{url} is not an address"));
        };
        match parsed.scheme() {
            "http" | "https" => {}
            "data" | "blob" | "about" => return Ok(()),
            other => return Err(format!("{other}: addresses are not opened")),
        }
        let Some(host) = parsed.host_str() else {
            return Err(format!("{url} names no site"));
        };
        let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
        if document && !self.sites.is_empty() && !otake_core::sites::allows(&self.sites, &host) {
            return Err(format!(
                "{host} is not one of the sites this workspace's agent may open ({})",
                self.sites.join(", ")
            ));
        }
        if self.private_network {
            return Ok(());
        }
        let addresses: Vec<IpAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => {
                let port = parsed.port_or_known_default().unwrap_or(443);
                match tokio::net::lookup_host((host.as_str(), port)).await {
                    Ok(found) => found.map(|address| address.ip()).collect(),
                    // A name that does not resolve fails in the browser, in its own words.
                    Err(_) => Vec::new(),
                }
            }
        };
        if addresses.iter().any(|ip| private(*ip)) {
            return Err(format!(
                "{host} is on this machine or the local network, which the agent's browser does not reach unless an admin allows it"
            ));
        }
        Ok(())
    }
}

pub struct Page {
    cdp: Arc<Cdp>,
    session: String,
    rules: Rules,
    refused: Arc<Mutex<Vec<String>>>,
    guard: tokio::task::JoinHandle<()>,
    /// Kept for its drop, which stops the browser.
    _engine: engine::Running,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.guard.abort();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Page {
    /// Starts a browser of its own for this page: nothing of another run is in it, and
    /// nothing of this one stays behind.
    pub async fn open(config: &BrowserSection, rules: Rules) -> Result<Page> {
        let engine = engine::start(config).await?;
        let cdp = Arc::new(Cdp::connect(&engine.socket).await?);
        let target = cdp
            .call("Target.createTarget", json!({"url": "about:blank"}), None)
            .await?;
        let target = target["targetId"].as_str().unwrap_or_default().to_owned();
        let attached = cdp
            .call(
                "Target.attachToTarget",
                json!({"targetId": target, "flatten": true}),
                None,
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or_else(|| Error::Unavailable("the browser opened no page".into()))?
            .to_owned();
        cdp.call("Page.enable", json!({}), Some(&session)).await?;
        cdp.call("Runtime.enable", json!({}), Some(&session))
            .await?;

        // Every request waits for the guard's yes.
        let refused: Arc<Mutex<Vec<String>>> = Arc::default();
        let mut events = cdp.events();
        cdp.call(
            "Fetch.enable",
            json!({"patterns": [{"urlPattern": "*"}]}),
            Some(&session),
        )
        .await?;
        let guard = {
            let (cdp, session, rules, refused) =
                (cdp.clone(), session.clone(), rules.clone(), refused.clone());
            tokio::spawn(async move {
                loop {
                    let event = match events.recv().await {
                        Ok(event) => event,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    };
                    if event.session.as_deref() != Some(session.as_str()) {
                        continue;
                    }
                    match event.method.as_str() {
                        "Fetch.requestPaused" => {
                            let request = event.params["requestId"].as_str().unwrap_or_default();
                            let url = event.params["request"]["url"].as_str().unwrap_or_default();
                            let document = event.params["resourceType"] == "Document";
                            let (method, params) = match rules.allow(url, document).await {
                                Ok(()) => ("Fetch.continueRequest", json!({"requestId": request})),
                                Err(why) => {
                                    if document {
                                        lock(&refused).push(why);
                                    }
                                    (
                                        "Fetch.failRequest",
                                        json!({"requestId": request, "errorReason": "BlockedByClient"}),
                                    )
                                }
                            };
                            let _ = cdp.call(method, params, Some(&session)).await;
                        }
                        // A page that asks something of the person gets a yes, and goes on.
                        "Page.javascriptDialogOpening" => {
                            let _ = cdp
                                .call(
                                    "Page.handleJavaScriptDialog",
                                    json!({"accept": true}),
                                    Some(&session),
                                )
                                .await;
                        }
                        _ => {}
                    }
                }
            })
        };
        Ok(Page {
            cdp,
            session,
            rules,
            refused,
            guard,
            _engine: engine,
        })
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.cdp.call(method, params, Some(&self.session)).await
    }

    /// Runs `expression` in the page and gives what it returns.
    async fn evaluate(&self, expression: &str) -> Result<Value> {
        let answer = self
            .call(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
            )
            .await?;
        if let Some(details) = answer.get("exceptionDetails") {
            let text = details["exception"]["description"]
                .as_str()
                .or_else(|| details["text"].as_str())
                .unwrap_or("the page refused");
            return Err(Error::Invalid(first_line(text)));
        }
        Ok(answer["result"]["value"].clone())
    }

    /// Waits until the page has loaded, or for a while when it never says so.
    async fn settle(&self) {
        // A click may start a navigation a moment later.
        tokio::time::sleep(Duration::from_millis(350)).await;
        let started = std::time::Instant::now();
        while started.elapsed() < LOAD_TIMEOUT {
            // While a page is being replaced there is nothing to ask yet.
            if let Ok(Value::String(state)) = self.evaluate("document.readyState").await {
                if state == "complete" {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Opens `url`.
    pub async fn goto(&self, url: &str) -> Result<()> {
        let url = if url.contains("://") {
            url.to_owned()
        } else {
            format!("https://{url}")
        };
        // Said here in the guard's words; the guard itself still sees the request.
        self.rules.allow(&url, true).await.map_err(Error::Invalid)?;
        lock(&self.refused).clear();
        let gone = tokio::time::timeout(
            LOAD_TIMEOUT,
            self.call("Page.navigate", json!({"url": url})),
        )
        .await;
        match gone {
            Ok(Ok(answer)) => {
                if let Some(error) = answer["errorText"].as_str().filter(|text| !text.is_empty()) {
                    return Err(self.why_not(&url, error));
                }
            }
            Ok(Err(e)) => return Err(self.why_not(&url, &e.to_string())),
            Err(_) => {
                return Err(Error::Unavailable(format!(
                    "{url} did not load in {} seconds",
                    LOAD_TIMEOUT.as_secs()
                )))
            }
        }
        self.settle().await;
        Ok(())
    }

    /// Why a page did not open: the guard's reason when it refused, else the browser's.
    fn why_not(&self, url: &str, error: &str) -> Error {
        match lock(&self.refused).pop() {
            Some(why) => Error::Invalid(why),
            None => Error::Unavailable(format!("{url} could not be opened: {}", first_line(error))),
        }
    }

    /// The address of the page, as the browser knows it: not asked of the page itself.
    pub async fn url(&self) -> Result<String> {
        let tree = self.call("Page.getFrameTree", json!({})).await?;
        Ok(tree["frameTree"]["frame"]["url"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    /// The host of the page.
    pub async fn host(&self) -> Result<String> {
        let url = self.url().await?;
        url::Url::parse(&url)
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
            .ok_or_else(|| Error::Invalid("no page is open".into()))
    }

    /// What the page shows now. `part` is the part of a long page, from 1.
    pub async fn look(&self, part: usize) -> Result<Seen> {
        let raw = self.evaluate(LOOK).await?;
        let seen: Value = raw
            .as_str()
            .and_then(|text| serde_json::from_str(text).ok())
            .ok_or_else(|| Error::Unavailable("the page could not be read".into()))?;
        let text: Vec<char> = seen["text"].as_str().unwrap_or_default().chars().collect();
        let parts = text.len().div_ceil(PART).max(1);
        let part = part.clamp(1, parts);
        let shown: String = text.iter().skip((part - 1) * PART).take(PART).collect();
        Ok(Seen {
            title: seen["title"].as_str().unwrap_or_default().to_owned(),
            url: self.url().await?,
            text: shown,
            part,
            parts,
            refused: std::mem::take(&mut *lock(&self.refused)),
        })
    }

    /// Runs `body` as a function of the control `control` and the arguments given. The
    /// arguments travel beside the script, not in it.
    async fn on_control(&self, control: u32, body: &str, arguments: Vec<Value>) -> Result<Value> {
        let found = self
            .call(
                "Runtime.evaluate",
                json!({"expression": format!("document.querySelector('[data-otake-ref=\"{control}\"]')")}),
            )
            .await?;
        let Some(object) = found["result"]["objectId"].as_str() else {
            return Err(Error::NotFound(format!(
                "the page has no control #{control} now: look at the page again, its controls are numbered anew each time"
            )));
        };
        let arguments: Vec<Value> = arguments
            .into_iter()
            .map(|value| json!({"value": value}))
            .collect();
        let answer = self
            .call(
                "Runtime.callFunctionOn",
                json!({
                    "objectId": object,
                    "functionDeclaration": format!("function() {{ {body} }}"),
                    "arguments": arguments,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
            )
            .await?;
        if let Some(details) = answer.get("exceptionDetails") {
            let text = details["exception"]["description"]
                .as_str()
                .or_else(|| details["text"].as_str())
                .unwrap_or("the page refused");
            return Err(Error::Invalid(first_line(text)));
        }
        Ok(answer["result"]["value"].clone())
    }

    /// Clicks a control. A link that would open another window opens here.
    pub async fn click(&self, control: u32) -> Result<()> {
        self.on_control(
            control,
            "if (this.disabled) throw new Error('this control is disabled'); \
             if (this.tagName === 'A') this.removeAttribute('target'); \
             this.scrollIntoView({block: 'center'}); this.click();",
            Vec::new(),
        )
        .await?;
        self.settle().await;
        Ok(())
    }

    /// Whether a control takes a password.
    pub async fn takes_password(&self, control: u32) -> Result<bool> {
        let kind = self
            .on_control(
                control,
                "return this.tagName === 'INPUT' ? (this.getAttribute('type') || 'text').toLowerCase() : this.tagName.toLowerCase();",
                Vec::new(),
            )
            .await?;
        Ok(kind == "password")
    }

    /// Types `text` into a field, in place of what is there. `secret` marks the field so
    /// that what it holds is not read back to the agent.
    pub async fn fill(&self, control: u32, text: &str, secret: bool) -> Result<()> {
        self.on_control(
            control,
            "const [text, secret] = arguments; \
             if (this.disabled || this.readOnly) throw new Error('this field cannot be typed into'); \
             this.scrollIntoView({block: 'center'}); this.focus(); \
             if (this.tagName === 'INPUT' || this.tagName === 'TEXTAREA') { \
               const kind = this.tagName === 'INPUT' ? HTMLInputElement : HTMLTextAreaElement; \
               Object.getOwnPropertyDescriptor(kind.prototype, 'value').set.call(this, text); \
             } else if (this.isContentEditable) { this.textContent = text; } \
             else throw new Error('this control is not a field'); \
             if (secret) this.setAttribute('data-otake-secret', ''); else this.removeAttribute('data-otake-secret'); \
             this.dispatchEvent(new Event('input', {bubbles: true})); \
             this.dispatchEvent(new Event('change', {bubbles: true}));",
            vec![json!(text), json!(secret)],
        )
        .await?;
        Ok(())
    }

    /// Sends the form a field belongs to, as Enter in the field does.
    pub async fn submit(&self, control: u32) -> Result<()> {
        self.on_control(
            control,
            "const form = this.form || this.closest('form'); \
             if (!form) throw new Error('this control is in no form: click the button that sends it'); \
             if (form.requestSubmit) form.requestSubmit(); else form.submit();",
            Vec::new(),
        )
        .await?;
        self.settle().await;
        Ok(())
    }

    /// Picks the option of a choice whose text or value is `option`.
    pub async fn choose(&self, control: u32, option: &str) -> Result<()> {
        self.on_control(
            control,
            "const [wanted] = arguments; \
             if (this.tagName !== 'SELECT') throw new Error('this control is not a choice: click it instead'); \
             const same = (text) => (text || '').replace(/\\s+/g, ' ').trim().toLowerCase() === wanted.trim().toLowerCase(); \
             const found = Array.from(this.options).find((option) => same(option.textContent) || same(option.value)); \
             if (!found) throw new Error('this choice has no option ' + wanted); \
             this.value = found.value; \
             this.dispatchEvent(new Event('input', {bubbles: true})); \
             this.dispatchEvent(new Event('change', {bubbles: true}));",
            vec![json!(option)],
        )
        .await?;
        self.settle().await;
        Ok(())
    }

    /// Sets a checkbox, a radio button or a switch.
    pub async fn check(&self, control: u32, on: bool) -> Result<()> {
        self.on_control(
            control,
            "const [on] = arguments; \
             const now = this.tagName === 'INPUT' ? this.checked : this.getAttribute('aria-checked') === 'true'; \
             if (now !== on) { this.scrollIntoView({block: 'center'}); this.click(); }",
            vec![json!(on)],
        )
        .await?;
        self.settle().await;
        Ok(())
    }

    /// Goes back to the page before.
    pub async fn back(&self) -> Result<()> {
        self.evaluate("history.back()").await?;
        self.settle().await;
        Ok(())
    }

    /// A picture of the page as it is drawn now, as PNG: what the window shows, or with
    /// `whole` the page from its top to its end (to a height no picture viewer chokes on).
    pub async fn picture(&self, whole: bool) -> Result<Vec<u8>> {
        use base64::Engine as _;
        let mut params = json!({"format": "png"});
        if whole {
            let metrics = self.call("Page.getLayoutMetrics", json!({})).await?;
            let size = match metrics.get("cssContentSize") {
                Some(size) => size.clone(),
                None => metrics["contentSize"].clone(),
            };
            if let (Some(width), Some(height)) = (size["width"].as_f64(), size["height"].as_f64()) {
                params["captureBeyondViewport"] = json!(true);
                params["clip"] = json!({
                    "x": 0, "y": 0, "width": width, "height": height.min(WHOLE_MAX), "scale": 1,
                });
            }
        }
        let shot = self.call("Page.captureScreenshot", params).await?;
        base64::engine::general_purpose::STANDARD
            .decode(shot["data"].as_str().unwrap_or_default())
            .map_err(|_| Error::Unavailable("the browser gave no picture".into()))
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    let line = line.strip_prefix("Error: ").unwrap_or(line);
    line.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_guard_refuses_this_machine_other_sites_and_other_schemes() {
        let open = Rules::default();
        for address in [
            "http://127.0.0.1:7878/api/session",
            "http://localhost/",
            "http://[::1]/",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.0.0.5/",
            "http://100.113.103.108/",
            "http://[::ffff:192.168.1.1]/",
        ] {
            assert!(open.allow(address, true).await.is_err(), "{address}");
            assert!(
                open.allow(address, false).await.is_err(),
                "{address} as a part of a page"
            );
        }
        for address in [
            "file:///etc/passwd",
            "chrome://settings",
            "ftp://example.com/x",
        ] {
            assert!(open.allow(address, true).await.is_err(), "{address}");
        }
        assert!(open.allow("https://93.184.216.34/", true).await.is_ok());
        assert!(open.allow("data:text/plain,hello", false).await.is_ok());

        // With the local network allowed, the workspace's sites still decide what is opened.
        let company = Rules {
            sites: vec!["erp.example.com".into(), "*.intra.example.com".into()],
            private_network: true,
        };
        assert!(company.allow("http://127.0.0.1:7878/", true).await.is_err());
        assert!(company
            .allow("https://erp.example.com/login", true)
            .await
            .is_ok());
        assert!(company
            .allow("https://a.intra.example.com/", true)
            .await
            .is_ok());
        assert!(company
            .allow("https://evil.example.net/", true)
            .await
            .is_err());
        // What an allowed page loads from elsewhere is its own business.
        assert!(company
            .allow("https://cdn.example.net/app.js", false)
            .await
            .is_ok());
    }
}

/// The page against a real browser and a site of its own. It runs where `OTAKE_TEST_BROWSER`
/// names an Obscura or a Chrome to drive (`OTAKE_TEST_BROWSER_ENGINE=chrome` for the
/// latter); elsewhere there is no browser to try it with.
#[cfg(test)]
pub(crate) mod live {
    use axum::extract::Form;
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::{Html, IntoResponse as _, Response};
    use axum::routing::get;
    use axum::Router;

    use super::*;

    const LOGIN: &str = r#"<!doctype html><html><head><title>Portal login</title></head><body>
<h1>Company portal</h1>
<form action="/login" method="post">
<label>User name <input name="username" type="text"></label>
<label>Password <input name="password" type="password"></label>
<label>Site <select name="site"><option value="jkt">Jakarta</option><option value="sby">Surabaya</option></select></label>
<label><input type="checkbox" name="remember"> Remember me</label>
<button type="submit">Sign in</button>
</form>
<a href="/help" target="_blank">Help</a>
</body></html>"#;

    #[derive(serde::Deserialize)]
    struct Login {
        username: String,
        password: String,
        site: String,
        remember: Option<String>,
    }

    async fn login(Form(form): Form<Login>) -> Response {
        if form.username == "budi" && form.password == "rahasia-123" {
            let cookie = format!("sid={}-{}", form.site, form.remember.is_some());
            (
                StatusCode::SEE_OTHER,
                [
                    (header::SET_COOKIE, cookie),
                    (header::LOCATION, "/report".to_owned()),
                ],
            )
                .into_response()
        } else {
            Html("<title>Portal login</title><h1>Wrong user name or password</h1>").into_response()
        }
    }

    async fn report(headers: HeaderMap) -> Response {
        let cookie = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        if !cookie.contains("sid=") {
            return (StatusCode::SEE_OTHER, [(header::LOCATION, "/")]).into_response();
        }
        Html(format!(
            "<title>Monthly report</title><h1>Monthly report</h1><p>Signed in: {cookie}</p>\
             <table><tr><th>Item</th><th>Qty</th></tr><tr><td>Bolts</td><td>120</td></tr></table>"
        ))
        .into_response()
    }

    /// The browser the environment names for these tests, allowed to reach this machine.
    pub(crate) fn browser() -> Option<BrowserSection> {
        Some(BrowserSection {
            engine: std::env::var("OTAKE_TEST_BROWSER_ENGINE").unwrap_or_default(),
            path: std::env::var("OTAKE_TEST_BROWSER").ok()?,
            private_network: true,
        })
    }

    /// A site on this machine with a sign-in (budi, rahasia-123) and a report behind it:
    /// its address.
    pub(crate) async fn site() -> String {
        let app = Router::new()
            .route("/", get(|| async { Html(LOGIN) }))
            .route("/login", axum::routing::post(login))
            .route("/report", get(report))
            .route(
                "/help",
                get(|| async { Html("<title>Help</title><h1>Help</h1><p>Ask the admin.</p>") }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let site = format!("http://{}", listener.local_addr().expect("an address"));
        tokio::spawn(async move {
            axum::serve(listener, app).await.ok();
        });
        site
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_is_read_filled_in_and_sent_and_the_guard_holds() {
        let Some(config) = browser() else {
            return;
        };
        let site = site().await;

        // Without leave to reach this machine, the page is not opened, and says why.
        let shut = Page::open(
            &BrowserSection {
                private_network: false,
                ..config.clone()
            },
            Rules::default(),
        )
        .await
        .expect("a browser");
        let refused = shut
            .goto(&site)
            .await
            .expect_err("this machine is not reached");
        assert!(refused.to_string().contains("local network"), "{refused}");
        drop(shut);

        let rules = Rules {
            sites: vec!["127.0.0.1".into()],
            private_network: true,
        };
        let page = Page::open(&config, rules).await.expect("a browser");
        let elsewhere = page
            .goto("https://example.com/")
            .await
            .expect_err("not one of the sites");
        assert!(
            elsewhere.to_string().contains("not one of the sites"),
            "{elsewhere}"
        );

        page.goto(&site).await.expect("opened");
        assert_eq!(page.host().await.expect("a host"), "127.0.0.1");
        let seen = page.look(1).await.expect("read");
        assert_eq!(seen.title, "Portal login");
        let number = |text: &str, marker: &str| -> u32 {
            let at = text
                .find(marker)
                .unwrap_or_else(|| panic!("no {marker} in {text}"));
            let open = text[..at].rfind("[#").expect("a control");
            text[open + 2..at]
                .split_whitespace()
                .next()
                .expect("a number")
                .parse()
                .expect("a number")
        };
        let (user, password) = (
            number(&seen.text, " field: User name"),
            number(&seen.text, " password field: Password"),
        );
        assert!(seen.text.contains("= (empty)"), "{}", seen.text);
        assert!(page.takes_password(password).await.expect("asked"));
        assert!(!page.takes_password(user).await.expect("asked"));

        // What comes from the vault is typed and never read back, a user name included.
        page.fill(user, "budi", true).await.expect("typed");
        page.fill(password, "rahasia-123", true)
            .await
            .expect("typed");
        page.choose(number(&seen.text, " choice: Site"), "Surabaya")
            .await
            .expect("chosen");
        page.check(number(&seen.text, " checkbox: Remember me"), true)
            .await
            .expect("checked");
        let filled = page.look(1).await.expect("read");
        assert!(
            !filled.text.contains("budi") && !filled.text.contains("rahasia"),
            "{}",
            filled.text
        );
        assert!(
            filled.text.contains("User name = (filled)"),
            "{}",
            filled.text
        );
        assert!(
            filled.text.contains("= \"Surabaya\"") && filled.text.contains("Remember me, on"),
            "{}",
            filled.text
        );

        page.submit(password).await.expect("sent");
        let report = page.look(1).await.expect("read");
        assert_eq!(report.title, "Monthly report");
        assert!(report.text.contains("# Monthly report"), "{}", report.text);
        assert!(
            report.text.contains("Signed in: sid=sby-true"),
            "{}",
            report.text
        );
        assert!(report.text.contains("Bolts | 120"), "{}", report.text);
        let window = page.picture(false).await.expect("a picture");
        let whole = page.picture(true).await.expect("a picture");
        assert!(window.starts_with(b"\x89PNG") && whole.starts_with(b"\x89PNG"));

        // A link that would open another window opens here, and back goes back.
        page.back().await.expect("went back");
        let again = page.look(1).await.expect("read");
        page.click(number(&again.text, " link: Help"))
            .await
            .expect("clicked");
        assert_eq!(page.look(1).await.expect("read").title, "Help");
        // A number of a page that is gone is not a control of this one.
        let stale = page.click(40).await.expect_err("no such control");
        assert!(stale.to_string().contains("no control #40"), "{stale}");
    }
}
