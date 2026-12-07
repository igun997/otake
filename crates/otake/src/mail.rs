//! Mail: the SMTP server an admin configured, and the few messages this
//! server writes (an invitation, a password reset, a summary of changes, a
//! test). Every message has a plain text part and the same words as HTML.

use std::time::Duration;

use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use otake_core::{Error, Result};

use crate::instance::{MailSection, MailSecurity, MemberRole};

/// A slow or silent mail server must not hold a request for long.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Changes named in one summary; the rest is counted.
pub const DIGEST_LINES: usize = 30;

/// One message, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Mail {
    pub subject: String,
    pub text: String,
    pub html: String,
}

fn failed(what: &str, error: &(dyn std::error::Error + 'static)) -> Error {
    // The useful part ("535 authentication failed") is often the cause.
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !message.contains(&cause_text) {
            message = format!("{message}: {cause_text}");
        }
        source = cause.source();
    }
    Error::invalid(format!("{what}: {message}"))
}

fn mailbox(name: &str, address: &str) -> Result<Mailbox> {
    let address = address
        .trim()
        .parse()
        .map_err(|_| Error::invalid(format!("{} is not a mail address", address.trim())))?;
    let name = name.trim();
    Ok(Mailbox::new(
        (!name.is_empty()).then(|| name.to_owned()),
        address,
    ))
}

fn transport(settings: &MailSection) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let host = settings.host.trim();
    let builder = match settings.security {
        MailSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host),
        MailSecurity::Starttls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host),
        MailSecurity::None => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(
            host,
        )),
    }
    .map_err(|e| failed("the mail server's address is not usable", &e))?;
    let mut builder = builder.port(settings.port).timeout(Some(TIMEOUT));
    if !settings.username.is_empty() {
        builder = builder.credentials(Credentials::new(
            settings.username.clone(),
            settings.password.clone(),
        ));
    }
    Ok(builder.build())
}

/// Hand `mail` for `to` to the configured SMTP server.
pub async fn send(settings: &MailSection, to: &str, mail: &Mail) -> Result<()> {
    if !settings.configured() {
        return Err(Error::invalid(
            "mail is not set up: give the SMTP server and the From address in Settings, Email",
        ));
    }
    let subject: String = mail.subject.chars().filter(|c| !c.is_control()).collect();
    let message = Message::builder()
        .from(mailbox(&settings.from_name, &settings.from)?)
        .to(mailbox("", to)?)
        .subject(subject)
        .multipart(MultiPart::alternative_plain_html(
            mail.text.clone(),
            mail.html.clone(),
        ))
        .map_err(|e| failed("the mail could not be written", &e))?;
    transport(settings)?
        .send(message)
        .await
        .map(|_| ())
        .map_err(|e| failed("the mail server did not take the mail", &e))
}

// ----- the messages ---------------------------------------------------------

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// What a message says, in the order it says it.
struct Body<'a> {
    heading: &'a str,
    /// Paragraphs of plain text.
    paragraphs: Vec<String>,
    /// Lines of a list between the paragraphs and the button.
    items: Vec<String>,
    /// A label and where it leads.
    action: Option<(&'a str, &'a str)>,
    /// Small print at the end.
    note: String,
}

impl Body<'_> {
    fn text(&self) -> String {
        let mut out = vec![self.heading.to_owned(), String::new()];
        for paragraph in &self.paragraphs {
            out.push(paragraph.clone());
            out.push(String::new());
        }
        if !self.items.is_empty() {
            out.extend(self.items.iter().map(|item| format!("- {item}")));
            out.push(String::new());
        }
        if let Some((label, link)) = self.action {
            out.push(format!("{label}: {link}"));
            out.push(String::new());
        }
        if !self.note.is_empty() {
            out.push(self.note.clone());
        }
        format!("{}\n", out.join("\n").trim_end())
    }

    fn html(&self) -> String {
        const TEXT: &str = "margin:0 0 14px;";
        let mut out = format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<meta name=\"color-scheme\" content=\"light\"><title>{title}</title></head>\
<body style=\"margin:0;padding:24px;background:#ffffff;color:#37352f;\
font-family:-apple-system,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;font-size:15px;line-height:1.5;\">\
<div style=\"max-width:520px;margin:0 auto;\">\
<h1 style=\"margin:0 0 16px;font-size:20px;line-height:1.3;font-weight:600;\">{title}</h1>",
            title = esc(self.heading)
        );
        for paragraph in &self.paragraphs {
            out.push_str(&format!("<p style=\"{TEXT}\">{}</p>", esc(paragraph)));
        }
        if !self.items.is_empty() {
            out.push_str("<ul style=\"margin:0 0 14px;padding-left:20px;\">");
            for item in &self.items {
                out.push_str(&format!("<li style=\"margin:0 0 4px;\">{}</li>", esc(item)));
            }
            out.push_str("</ul>");
        }
        if let Some((label, link)) = self.action {
            out.push_str(&format!(
                "<p style=\"margin:20px 0;\"><a href=\"{link}\" style=\"display:inline-block;padding:9px 16px;\
background:#2383e2;color:#ffffff;border-radius:6px;text-decoration:none;font-weight:500;\">{label}</a></p>\
<p style=\"margin:0 0 14px;font-size:13px;color:#787774;\">If the button does not work, open this address: \
<a href=\"{link}\" style=\"color:#787774;\">{link}</a></p>",
                link = esc(link),
                label = esc(label),
            ));
        }
        if !self.note.is_empty() {
            out.push_str(&format!(
                "<p style=\"margin:20px 0 0;padding-top:14px;border-top:1px solid #e9e9e7;font-size:13px;color:#787774;\">{}</p>",
                esc(&self.note)
            ));
        }
        out.push_str("</div></body></html>");
        out
    }

    fn mail(&self, subject: String) -> Mail {
        Mail {
            subject,
            text: self.text(),
            html: self.html(),
        }
    }
}

pub fn invitation(workspace: &str, role: MemberRole, link: &str) -> Mail {
    let may = match role {
        MemberRole::Editor => "read and change",
        MemberRole::Viewer => "read",
    };
    Body {
        heading: &format!("You are invited to {workspace}"),
        paragraphs: vec![format!(
            "You were invited to the workspace {workspace} on Otake as {}: you can {may} its notes and files.",
            role.word()
        )],
        items: Vec::new(),
        action: Some(("Join the workspace", link)),
        note: "The link works for 7 days, once. If you did not expect this mail, ignore it: nothing happens until the link is opened.".into(),
    }
    .mail(format!("You are invited to {workspace} on Otake"))
}

pub fn password_reset(link: &str) -> Mail {
    Body {
        heading: "Choose a new password",
        paragraphs: vec![
            "Someone asked for a new password for your Otake account. Open the link to choose one."
                .into(),
        ],
        items: Vec::new(),
        action: Some(("Choose a new password", link)),
        note: "The link works for 1 hour, once. If this was not you, ignore this mail: your password stays as it is.".into(),
    }
    .mail("Choose a new Otake password".into())
}

pub fn test() -> Mail {
    Body {
        heading: "Otake can send mail",
        paragraphs: vec![
            "This is the test mail from Settings, Email. Invitations and summaries of changes will come from this address."
                .into(),
        ],
        items: Vec::new(),
        action: None,
        note: String::new(),
    }
    .mail("Otake can send mail".into())
}

/// A summary of what others changed in a workspace. `changes` are sentences,
/// newest first; only the first [`DIGEST_LINES`] are named.
pub fn digest(workspace: &str, changes: &[String], link: Option<&str>) -> Mail {
    let more = changes.len().saturating_sub(DIGEST_LINES);
    let mut items: Vec<String> = changes.iter().take(DIGEST_LINES).cloned().collect();
    if more > 0 {
        items.push(format!("and {more} more"));
    }
    Body {
        heading: &format!("Changes in {workspace}"),
        paragraphs: vec![format!("Since the last summary, in the workspace {workspace}:")],
        items,
        action: link.map(|link| ("Open the workspace", link)),
        note: "You get this because you are a member of this workspace. Turn it off in Otake under Settings, Account.".into(),
    }
    .mail(format!("Changes in {workspace}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_typed_cannot_become_markup() {
        let mail = invitation(
            "<script>alert(1)</script> & co",
            MemberRole::Viewer,
            "https://notes.example/invite/abc?x=\"1\"",
        );
        assert!(!mail.html.contains("<script>"));
        assert!(mail
            .html
            .contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; co"));
        assert!(mail
            .html
            .contains("href=\"https://notes.example/invite/abc?x=&quot;1&quot;\""));
        // The text part says the same and carries the link as it is.
        assert!(mail.text.contains("<script>alert(1)</script> & co"));
        assert!(mail
            .text
            .contains("https://notes.example/invite/abc?x=\"1\""));
    }

    #[test]
    fn a_long_summary_names_the_first_changes_and_counts_the_rest() {
        let changes: Vec<String> = (0..DIGEST_LINES + 5)
            .map(|n| format!("change {n}"))
            .collect();
        let mail = digest("Notes", &changes, None);
        assert!(mail.text.contains("- change 0\n"));
        assert!(mail
            .text
            .contains(&format!("- change {}\n", DIGEST_LINES - 1)));
        assert!(!mail.text.contains(&format!("change {DIGEST_LINES}\n")));
        assert!(mail.text.contains("- and 5 more"));
        assert!(!mail.text.contains("Open the workspace"));
    }
}
