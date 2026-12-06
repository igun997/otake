//! Front matter as properties: one row per key, the key with an icon for its
//! type, and the value as text, a chip, a tag, a link or a box.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, relative, AnyElement, Context};

use crate::assets::IconName;
use crate::markdown::frontmatter::{is_url, kind_of, wiki_value, Property, PropertyKind};
use crate::markdown::{link_base, Link, Style};
use crate::theme;
use crate::ui;

use super::inline::hit;
use super::{Pass, Reader};

impl Reader {
    /// The properties block: a list of rows with a hairline under them.
    pub(super) fn properties(
        &self,
        properties: &[Property],
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut block = div()
            .w_full()
            .mb(px(24.))
            .pb(px(12.))
            .border_b_1()
            .border_color(pass.palette.border)
            .text_size(theme::TEXT_UI);
        for property in properties {
            block = block.child(self.property(property, pass, cx));
        }
        block.into_any_element()
    }

    fn property(&self, property: &Property, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        let kind = kind_of(property);
        let icon = match kind {
            PropertyKind::Text => IconName::Type,
            PropertyKind::Date => IconName::Calendar,
            PropertyKind::List => IconName::List,
            PropertyKind::Link => IconName::Link,
            PropertyKind::Number => IconName::Hash,
            PropertyKind::Checkbox => IconName::SquareCheck,
        };
        let name = div()
            .w(px(160.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(pass.palette.text_muted)
            .child(ui::icon(icon, px(16.), pass.palette.icon))
            .child(self.plain(&property.key, pass));
        let value = self.property_value(property, kind, pass, cx);
        div()
            .flex()
            .items_center()
            .min_h(px(34.))
            .child(name)
            .child(value)
            .into_any_element()
    }

    /// The value of a property, as its kind shows it.
    fn property_value(
        &self,
        property: &Property,
        kind: PropertyKind,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut value = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.));
        match kind {
            PropertyKind::Checkbox => {
                let checked = property
                    .values
                    .first()
                    .is_some_and(|value| value.eq_ignore_ascii_case("true"));
                value = value.child(self.checkbox(checked, &pass.palette));
            }
            PropertyKind::List if property.key.eq_ignore_ascii_case("tags") => {
                for tag in &property.values {
                    let name = tag.trim_start_matches('#').trim();
                    if !name.is_empty() {
                        value = value.child(self.tag(name, pass, cx));
                    }
                }
            }
            PropertyKind::List => {
                for item in &property.values {
                    let chip = div()
                        .h(px(20.))
                        .px(px(6.))
                        .max_w(relative(1.))
                        .rounded(theme::RADIUS_SM)
                        .bg(pass.palette.bg_tag)
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(self.property_item(item, pass, cx));
                    value = value.child(chip);
                }
            }
            _ => {
                for (index, item) in property.values.iter().enumerate() {
                    if index > 0 {
                        value = value.child(self.plain(", ", pass));
                    }
                    value = value.child(self.property_item(item, pass, cx));
                }
            }
        }
        value.into_any_element()
    }

    /// One value: a wikilink, an address, or text.
    fn property_item(&self, item: &str, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        if let Some((target, alias)) = wiki_value(item) {
            let label = alias.unwrap_or_else(|| target.clone());
            let unresolved =
                hit(&pass.resolved, &target).is_none() && !link_base(&target).is_empty();
            let link = Link::Note(target);
            return self.token(
                &label,
                Style::default(),
                Some((&link, unresolved)),
                pass,
                cx,
            );
        }
        if is_url(item) {
            let link = Link::Web(item.to_owned());
            return self.token(item, Style::default(), Some((&link, false)), pass, cx);
        }
        self.plain(item, pass)
    }
}
