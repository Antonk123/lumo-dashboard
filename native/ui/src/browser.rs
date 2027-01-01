use crate::{Action, Effect as Command, *};
use gloo_timers::callback::{Interval, Timeout};
use leptos::prelude::{Effect as ReactiveEffect, *};
use std::cell::{Cell, RefCell};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Element, Event, HtmlElement, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement,
    RequestInit, Response,
};

type Model = RwSignal<App, LocalStorage>;
thread_local! {
    static GENERATION:Cell<u64>=const{Cell::new(0)};
    static FEED:Cell<u64>=const{Cell::new(0)};
    static METRICS:Cell<u64>=const{Cell::new(0)};
    static STREAM:RefCell<Option<web_sys::EventSource>>=const{RefCell::new(None)};
    static SWIPE:Cell<Option<(i32,i32)>>=const{Cell::new(None)};
    static PICK:Cell<u64>=const{Cell::new(0)};
}
fn window() -> web_sys::Window {
    web_sys::window().unwrap()
}
fn doc() -> web_sys::Document {
    window().document().unwrap()
}
fn listen(el: &web_sys::EventTarget, name: &str, handler: impl FnMut(Event) + 'static) {
    let cb = Closure::wrap(Box::new(handler) as Box<dyn FnMut(Event)>);
    el.add_event_listener_with_callback(name, cb.as_ref().unchecked_ref())
        .unwrap();
    cb.forget();
}
fn bind(model: Model) {
    let d = doc();
    for kind in ["input", "change", "submit", "click"] {
        listen(&d, kind, move |e| {
            let Some(target) = e.target().and_then(|v| v.dyn_into::<Element>().ok()) else {
                return;
            };
            if kind == "click" && target.tag_name() == "DIALOG" {
                close(model, &target);
                return;
            }
            let el = if kind == "click" {
                let Some(button) = target
                    .closest("button[data-act],a[data-act],[role=button][data-act]")
                    .ok()
                    .flatten()
                else {
                    return;
                };
                if button.has_attribute("disabled") {
                    return;
                }
                e.prevent_default();
                button
            } else {
                target
            };
            if kind == "submit" {
                e.prevent_default()
            }
            let Some(name) = el.get_attribute("data-act") else {
                return;
            };
            let mut action = Action {
                name,
                kind: kind.into(),
                id: el.get_attribute("data-id").unwrap_or_default(),
                extra: el.get_attribute("data-extra").unwrap_or_default(),
                ..Default::default()
            };
            if let Some(input) = el.dyn_ref::<HtmlInputElement>() {
                let mode = input.type_();
                if matches!(mode.as_str(), "checkbox" | "radio" | "file") != (kind == "change") {
                    return;
                }
                action.value = input.value();
                action.checked = input.checked();
                if mode == "file" {
                    let Some(file) = input.files().and_then(|f| f.item(0)) else {
                        return;
                    };
                    input.set_value("");
                    action.extra = file.name();
                    let limit = if action.name == "transfer-file" {
                        transfer::FILE_LIMIT as f64
                    } else {
                        524288.0
                    };
                    dispatch(
                        model,
                        Action {
                            name: format!("{}-start", action.name),
                            kind: "change".into(),
                            ..Default::default()
                        },
                    );
                    let epoch = GENERATION.get();
                    let pick = PICK.get() + 1;
                    PICK.set(pick);
                    spawn_local(async move {
                        let text = if file.size() <= limit {
                            JsFuture::from(file.text())
                                .await
                                .ok()
                                .and_then(|v| v.as_string())
                        } else {
                            None
                        };
                        // A slower read must not replace what a later pick shows.
                        if epoch != GENERATION.get() || pick != PICK.get() {
                            return;
                        }
                        if let Some(text) = text {
                            action.value = text
                        } else {
                            action.name.push_str("-error")
                        }
                        dispatch(model, action)
                    });
                    return;
                }
            } else if let Some(input) = el.dyn_ref::<HtmlTextAreaElement>() {
                if kind != "input" {
                    return;
                }
                action.value = input.value();
            } else if let Some(select) = el.dyn_ref::<HtmlSelectElement>() {
                if kind != "change" {
                    return;
                }
                action.value = select.value();
            } else if let Some(form) = el.dyn_ref::<web_sys::HtmlFormElement>() {
                let Ok(fields) = web_sys::FormData::new_with_form(form) else {
                    return;
                };
                action.fields = json!({});
                if let Ok(Some(entries)) = js_sys::try_iter(&fields) {
                    for item in entries.flatten() {
                        let pair = js_sys::Array::from(&item);
                        if let (Some(key), Some(value)) =
                            (pair.get(0).as_string(), pair.get(1).as_string())
                        {
                            action.fields[key] = Value::String(value);
                        }
                    }
                }
            }
            dispatch(model, action);
        });
    }
    let cancel = Closure::wrap(Box::new(move |event: Event| {
        // Cancelling a file picker also fires `cancel`, from its input. Keep that dialog open.
        if let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok())
            && target.tag_name() == "DIALOG"
        {
            event.prevent_default();
            close(model, &target)
        }
    }) as Box<dyn FnMut(Event)>);
    d.add_event_listener_with_callback_and_bool("cancel", cancel.as_ref().unchecked_ref(), true)
        .unwrap();
    cancel.forget();
    listen(&d, "keydown", move |ev| {
        let e = ev.unchecked_into::<web_sys::KeyboardEvent>();
        if e.key() == "Escape"
            && !e.is_composing()
            && let Ok(Some(dialog)) = doc().query_selector("dialog[open]")
        {
            e.prevent_default();
            close(model, &dialog);
            return;
        }
        if (e.ctrl_key() || e.meta_key()) && e.key().eq_ignore_ascii_case("k") {
            e.prevent_default();
            if model.with_untracked(|a| !a.busy && a.data.is_object())
                && doc().query_selector("dialog").unwrap().is_none()
            {
                dispatch(
                    model,
                    Action {
                        name: "board-show".into(),
                        id: "Search".into(),
                        kind: "click".into(),
                        ..Default::default()
                    },
                );
            }
        }
        if e.key() == "Enter"
            && !e.is_composing()
            && model.with_untracked(|a| a.panel == "Search")
            && doc()
                .active_element()
                .is_some_and(|el| el.tag_name() == "INPUT")
        {
            e.prevent_default();
            if let Ok(Some(el)) = doc().query_selector("dialog .result") {
                el.unchecked_into::<HtmlElement>().click();
            }
        }
    });
    listen(&d, "touchstart", |event| {
        let e = event.unchecked_into::<web_sys::TouchEvent>();
        SWIPE.set(None);
        if e.touches().length() == 1
            && e.target()
                .and_then(|v| v.dyn_into::<Element>().ok())
                .is_some_and(|el| el.closest("[data-deck-swipe]").ok().flatten().is_some())
            && let Some(t) = e.touches().item(0)
        {
            SWIPE.set(Some((t.client_x(), t.client_y())))
        }
    });
    listen(&d, "touchend", move |event| {
        let e = event.unchecked_into::<web_sys::TouchEvent>();
        if let (Some((x, y)), Some(t)) = (SWIPE.take(), e.changed_touches().item(0)) {
            let delta = x - t.client_x();
            if delta.abs() > 45 && delta.abs() > (y - t.client_y()).abs() * 2 {
                dispatch(
                    model,
                    Action {
                        name: if delta > 0 { "deck-next" } else { "deck-prev" }.into(),
                        kind: "click".into(),
                        ..Default::default()
                    },
                )
            }
        }
    });
    listen(&d, "touchcancel", |_| SWIPE.set(None));
    listen(&d, "visibilitychange", move |_| {
        if !doc().hidden() {
            refresh(model)
        }
    });
    if let Ok(Some(mq)) = window().match_media("(prefers-color-scheme: light)") {
        listen(&mq, "change", move |_| model.update(|_| {}));
    }
    // A cached authenticated document must revalidate after history navigation.
    listen(&window(), "pageshow", |ev| {
        if js_sys::Reflect::get(&ev, &"persisted".into())
            .ok()
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            let _ = window().location().reload();
        }
    });
}
fn close(model: Model, el: &Element) {
    dispatch(
        model,
        Action {
            name: if el.has_attribute("data-modal") {
                "attention-close"
            } else if el.has_attribute("data-deck-modal") {
                "deck-close"
            } else {
                "close"
            }
            .into(),
            kind: "click".into(),
            ..Default::default()
        },
    );
}
fn dispatch(model: Model, action: Action) {
    let effect = model.try_update(|a| a.handle(&action)).unwrap();
    perform(model, effect);
    let next = model.try_update(attention::sync).unwrap();
    perform(model, next);
}

type Reply = (u16, Value, String);
async fn fetch(path: &str, method: &str, body: &Value, tag: &str) -> Result<Reply, JsValue> {
    let options = RequestInit::new();
    options.set_method(method);
    options.set_cache(web_sys::RequestCache::NoStore);
    options.set_redirect(web_sys::RequestRedirect::Error);
    options.set_credentials(web_sys::RequestCredentials::SameOrigin);
    let headers = web_sys::Headers::new()?;
    if method != "GET" {
        headers.set("Content-Type", "application/json")?;
        headers.set("X-Lumo", "1")?;
        if !tag.is_empty() {
            headers.set("If-Match", tag)?
        }
        options.set_body(&body.to_string().into());
    }
    options.set_headers(&headers);
    let controller = web_sys::AbortController::new()?;
    options.set_signal(Some(&controller.signal()));
    let _timeout = Timeout::new(15000, move || controller.abort());
    let response: Response =
        JsFuture::from(window().fetch_with_str_and_init(&format!("/api/{path}"), &options))
            .await?
            .dyn_into()?;
    let tag = response.headers().get("etag")?.unwrap_or_default();
    let text = JsFuture::from(response.text()?)
        .await?
        .as_string()
        .unwrap_or_default();
    let value = if response.status() == 204 {
        Value::Null
    } else {
        serde_json::from_str(&text).map_err(|_| JsValue::NULL)?
    };
    Ok((response.status(), value, tag))
}
async fn request(path: &str, method: &str, body: &Value, tag: &str) -> Reply {
    fetch(path, method, body, tag).await.unwrap_or_default()
}
fn error(status: u16, body: &Value) -> String {
    if status == 0 {
        "Cannot reach Lumo. Check your connection and try again.".into()
    } else {
        body["error"]
            .as_str()
            .unwrap_or("Request failed. Please try again.")
            .into()
    }
}
fn signed_out(model: Model) {
    GENERATION.set(GENERATION.get() + 1);
    if let Some(source) = STREAM.take() {
        source.close()
    }
    model.set(App::default());
}
fn sample(model: Model, feed: bool) {
    if !model.with_untracked(|a| if feed { a.admin() } else { !a.user.is_null() }) {
        return;
    }
    let generation = GENERATION.get();
    let counter = if feed { &FEED } else { &METRICS };
    let number = counter.get() + 1;
    counter.set(number);
    if feed {
        model.update(|a| a.feed_pending = true)
    }
    spawn_local(async move {
        let (status, value, _) = request(
            if feed { "discovery" } else { "metrics" },
            "GET",
            &Value::Null,
            "",
        )
        .await;
        if counter.get() != number || generation != GENERATION.get() {
            return;
        }
        if status == 401 {
            signed_out(model);
            return;
        }
        model.update(|a| {
            if feed {
                a.feed_pending = false;
                a.feed_failed = status != 200 || value["state"] == "invalid";
                if !a.feed_failed {
                    a.feed = value
                }
                discover::refreshed(a);
            } else {
                a.metrics = if status == 200 { value } else { Value::Null };
            }
        });
    });
}
fn refresh(model: Model) {
    if model.with_untracked(|a| a.user.is_null()) {
        return;
    }
    sample(model, false);
    sample(model, true);
    perform(model, model.try_update(attention::refresh).unwrap());
}
fn connect(model: Model) {
    if model.with_untracked(App::admin)
        && let Ok(source) = web_sys::EventSource::new("/api/events")
    {
        listen(&source, "message", move |_| {
            if !doc().hidden() {
                sample(model, true);
                perform(model, model.try_update(attention::refresh).unwrap());
            }
        });
        STREAM.set(Some(source));
    }
    refresh(model);
}
fn perform(model: Model, effect: Command) {
    match effect {
        Command::None => (),
        Command::Focus(selector) => dom::focus(selector),
        Command::Feed => sample(model, true),
        Command::Export => {
            model.update(|a| a.error.clear());
            let epoch = GENERATION.get();
            spawn_local(async move {
                // Read again, so the file is not older than what another tab has saved.
                let (status, data, _) =
                    request("dashboard?layout=3", "GET", &Value::Null, "").await;
                if epoch != GENERATION.get() {
                    return;
                }
                if status == 401 {
                    signed_out(model);
                    return;
                }
                let failed = if status != 200 {
                    Some(error(status, &data))
                } else {
                    let at = String::from(js_sys::Date::new_0().to_iso_string());
                    let name = format!("lumo-dashboard-{}.json", &at[..10]);
                    download(&name, &transfer::export(&data, &at))
                        .err()
                        .map(|_| "Could not create the file.".into())
                };
                if let Some(message) = failed {
                    model.update(|a| a.error = message);
                }
            });
        }
        Command::Account(focus) => {
            if !focus.is_empty() {
                dom::focus(focus);
            }
            let epoch = GENERATION.get();
            spawn_local(async move {
                let (status, body, _) = request("account", "GET", &Value::Null, "").await;
                if epoch != GENERATION.get() {
                    return;
                }
                if status == 401 {
                    signed_out(model);
                    return;
                }
                // A change in progress replies with newer details.
                model.update(|a| {
                    if !a.busy {
                        a.account = if status == 200 { body } else { Value::Null };
                    }
                });
            });
        }
        Command::Open(url) => {
            if let Some(link) = safe_url(&url) {
                let _ = window().open_with_url_and_target_and_features(
                    &link,
                    "_blank",
                    "noopener,noreferrer",
                );
            }
        }
        Command::Attention(id, path, method, payload, tag) => {
            let epoch = GENERATION.get();
            spawn_local(async move {
                let (status, body, etag) = request(&path, &method, &payload, &tag).await;
                if epoch != GENERATION.get() {
                    return;
                }
                if status == 401 {
                    signed_out(model);
                    return;
                }
                let next = model
                    .try_update(|a| attention::response(a, id, status, body, etag))
                    .unwrap();
                perform(model, next);
            });
        }
        operation => {
            if model.with_untracked(|a| a.busy) {
                return;
            }
            let mut tag = String::new();
            let (path, method, body) = match &operation {
                Command::Save(changes, _) => {
                    let data = model.with_untracked(|a| {
                        tag = a.etag.clone();
                        merged(&a.data, changes)
                    });
                    ("dashboard?layout=3", "PUT", data)
                }
                Command::Login(fields) => (
                    if model.with_untracked(|a| a.needs_setup) {
                        "setup"
                    } else {
                        "login"
                    },
                    "POST",
                    fields.clone(),
                ),
                Command::Logout => ("logout", "POST", json!({})),
                Command::Create(fields) => ("users", "POST", fields.clone()),
                Command::AccountChange(path, fields, _) => (*path, "POST", fields.clone()),
                _ => unreachable!(),
            };
            model.update(|a| {
                a.busy = true;
                a.error.clear()
            });
            let epoch = GENERATION.get();
            spawn_local(async move {
                let (status, result, new_tag) = request(path, method, &body, &tag).await;
                if epoch != GENERATION.get() {
                    return;
                }
                if !(200..300).contains(&status) {
                    if status == 401 && !matches!(operation, Command::Login(_)) {
                        signed_out(model);
                        return;
                    }
                    model.update(|a| {
                        a.busy = false;
                        a.error = error(status, &result)
                    });
                    return;
                }
                match operation {
                    Command::Login(_) => {
                        let (status, data, etag) =
                            request("dashboard?layout=3", "GET", &Value::Null, "").await;
                        if status == 401 {
                            signed_out(model);
                            return;
                        }
                        let mut app = App {
                            user: result["user"].clone(),
                            data,
                            etag,
                            page: "home".into(),
                            ..Default::default()
                        };
                        if status != 200 {
                            app.board.load_error = error(status, &app.data);
                            app.data = Value::Null;
                        }
                        model.set(app);
                        connect(model);
                    }
                    Command::Logout => signed_out(model),
                    Command::Save(_, close) => {
                        model.update(|a| {
                            a.busy = false;
                            a.data = result;
                            a.etag = new_tag;
                            if let Some(selector) = a.editors.refocus.take() {
                                dom::focus(selector)
                            }
                            board::reconcile(a);
                            if close {
                                a.show("", "")
                            }
                        });
                        perform(model, model.try_update(attention::sync).unwrap());
                    }
                    Command::Create(_) => {
                        model.update(|a| {
                            a.busy = false;
                            settings::done(a, "Account created. They can now sign in.");
                        });
                        perform(model, Command::Account(String::new()));
                    }
                    Command::AccountChange(_, _, notice) => model.update(|a| {
                        a.busy = false;
                        a.account = result;
                        settings::done(a, notice);
                    }),
                    _ => {}
                }
            });
        }
    }
}
fn download(name: &str, text: &str) -> Result<(), JsValue> {
    let parts = js_sys::Array::of1(&text.into());
    let blob = web_sys::Blob::new_with_str_sequence(&parts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let link = doc().create_element("a")?;
    link.set_attribute("href", &url)?;
    link.set_attribute("download", name)?;
    link.unchecked_into::<HtmlElement>().click();
    // The browser reads the file after the click returns.
    Timeout::new(60_000, move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    })
    .forget();
    Ok(())
}
#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let initial = doc()
        .get_element_by_id("initial")
        .ok_or("Missing initial data")?;
    let seed: Initial =
        serde_json::from_str(&initial.get_attribute("data-state").ok_or("Missing state")?)
            .map_err(|_| "Invalid initial data")?;
    initial.remove();
    leptos::mount::hydrate_body(move || {
        let app = App::from_initial(seed);
        let markup = app.render().into_string();
        let model = RwSignal::new_local(app);
        bind(model);
        ReactiveEffect::new(move |_| {
            model.with(|a| dom::render(&doc(), &a.render().into_string(), s(&a.data["theme"])));
        });
        connect(model);
        Interval::new(60_000, move || {
            if !doc().hidden() {
                sample(model, false);
                sample(model, true)
            }
        })
        .forget();
        Interval::new(10_000, move || {
            if !doc().hidden() && model.with_untracked(App::admin) {
                perform(model, model.try_update(attention::refresh).unwrap())
            }
        })
        .forget();
        Interval::new(15_000, move || {
            if !doc().hidden() && model.with_untracked(|a| !a.user.is_null()) {
                model.update(|_| {})
            }
        })
        .forget();
        view! {<div id="root" inert=true inner_html=markup></div>}
    });
    if window().is_secure_context() {
        let _ = window().navigator().service_worker().register("/sw.js");
    }
    Ok(())
}
