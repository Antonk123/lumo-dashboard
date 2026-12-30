//! Patch changed nodes in place so text selections, modal focus and scroll positions survive telemetry.
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use web_sys::{
    Document, Element, HtmlDialogElement, HtmlElement, HtmlInputElement, HtmlTextAreaElement, Node,
};

thread_local! {
    static OPENER:RefCell<Option<(HtmlElement, String)>>=const{RefCell::new(None)};
    static FOCUS:RefCell<Option<String>>=const{RefCell::new(None)};
}
pub fn focus(selector: String) {
    FOCUS.with_borrow_mut(|s| *s = Some(selector))
}
fn patch(old: &Node, new: &Node) {
    if old.is_equal_node(Some(new)) {
        return;
    }
    if old.node_name() != new.node_name() {
        if let Some(parent) = old.parent_node() {
            let _ = parent.replace_child(new, old);
        }
        return;
    }
    let (Some(a), Some(b)) = (old.dyn_ref::<Element>(), new.dyn_ref::<Element>()) else {
        old.set_node_value(new.node_value().as_deref());
        return;
    };
    for key in ["data-panel", "data-act", "name", "type"] {
        if a.get_attribute(key) != b.get_attribute(key) {
            if let Some(parent) = old.parent_node() {
                let _ = parent.replace_child(new, old);
            }
            return;
        }
    }
    let attrs = a.attributes();
    for i in (0..attrs.length()).rev() {
        let key = attrs.item(i).unwrap().name();
        if !b.has_attribute(&key) && !(key == "open" && a.tag_name() == "DIALOG") {
            let _ = a.remove_attribute(&key);
        }
    }
    let attrs = b.attributes();
    for i in 0..attrs.length() {
        let attr = attrs.item(i).unwrap();
        if a.get_attribute(&attr.name()).as_deref() != Some(&attr.value()) {
            let _ = a.set_attribute(&attr.name(), &attr.value());
        }
    }
    if let Some(input) = a.dyn_ref::<HtmlInputElement>() {
        if let Some(value) = b.get_attribute("value")
            && input.value() != value
        {
            input.set_value(&value);
        }
        if input.type_() == "checkbox" {
            input.set_checked(b.has_attribute("checked"));
        }
    }
    if let Some(text) = a.dyn_ref::<HtmlTextAreaElement>() {
        let value = b.text_content().unwrap_or_default();
        if text.value() != value {
            text.set_value(&value);
        }
    }
    children(old, new);
    if let Some(select) = a.dyn_ref::<web_sys::HtmlSelectElement>()
        && let Ok(Some(option)) = a.query_selector("option[selected]")
        && let Some(value) = option.get_attribute("value")
        && select.value() != value
    {
        select.set_value(&value);
    }
}
fn children(old: &Node, new: &Node) {
    let mut left = old.first_child();
    let mut right = new.first_child();
    while let Some(next) = right.take() {
        right = next.next_sibling();
        if let Some(current) = left.take() {
            left = current.next_sibling();
            patch(&current, &next);
        } else {
            let _ = old.append_child(&next);
        }
    }
    while let Some(extra) = left.take() {
        left = extra.next_sibling();
        let _ = old.remove_child(&extra);
    }
}
pub fn render(doc: &Document, markup: &str, theme: &str) {
    let Some(root) = doc.get_element_by_id("root") else {
        return;
    };
    let temp = doc.create_element("div").unwrap();
    // Only Maud output. Operator and account data are escaped at the template boundary.
    temp.set_inner_html(markup);
    let dialog = |el: &Element| el.query_selector("dialog").ok().flatten();
    let old = dialog(&root);
    let next = dialog(&temp);
    if old.is_none() && next.is_some() {
        OPENER.with_borrow_mut(|opener| {
            *opener = doc.active_element().and_then(|el| {
                let id = el.id();
                el.dyn_into().ok().map(|control| (control, id))
            });
        });
    }
    if let Some(previous) = &old
        && let Some(d) = previous.dyn_ref::<HtmlDialogElement>()
        && (next.is_none()
            || previous.get_attribute("data-panel")
                != next.as_ref().and_then(|n| n.get_attribute("data-panel")))
    {
        d.close();
    }
    children(&root, &temp);
    if let Some(el) = dialog(&root)
        && let Some(d) = el.dyn_ref::<HtmlDialogElement>()
        && !d.open()
    {
        let _ = d.show_modal();
        if let Some(title) = el.get_attribute("data-panel")
            && !matches!(title.as_str(), "Discover" | "Widgets")
            && let Ok(Some(field)) = el.query_selector("input:not([type=hidden])")
        {
            focus_element(field);
        }
    }
    if old.is_some()
        && next.is_none()
        && let Some((opener, id)) = OPENER.take()
    {
        // A responsive deck can move the trigger to another grid slot.
        if !id.is_empty() && let Some(current) = doc.get_element_by_id(&id) {
            focus_element(current);
        } else {
            let _ = opener.focus();
        }
    }
    if let Some(selector) = FOCUS.take()
        && let Ok(Some(el)) = doc.query_selector(&selector)
    {
        focus_element(el);
    }
    let light = theme == "light"
        || theme == "system"
            && web_sys::window()
                .unwrap()
                .match_media("(prefers-color-scheme: light)")
                .ok()
                .flatten()
                .is_some_and(|q| q.matches());
    if let Some(el) = doc.document_element() {
        let _ = el.set_attribute("data-theme", if light { "light" } else { "dark" });
    }
    let _ = root.remove_attribute("inert");
    let _ = root.set_attribute("data-ready", "true");
}
fn focus_element(el: Element) {
    if let Some(control) = el.dyn_ref::<HtmlElement>() {
        let _ = control.focus();
    }
}
