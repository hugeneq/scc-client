// SoundCloud Widget API внутри WebView2: ключи не нужны.
// Окно браузера убрано за край, управляет им наш плеер.
use std::borrow::Cow;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::ComponentHandle;
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::http::Response;
use wry::{
    ProxyConfig, ProxyEndpoint, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
};

use crate::App;

const PAGE: &str = include_str!("widget.html");

#[derive(Default)]
struct Inner {
    view: Option<WebView>,
    context: Option<WebContext>,
    building: bool,
    ready: bool,             // страница загрузила api.js
    pending: Option<String>, // команда, которая ждёт загрузки
}

#[derive(Clone, Default)]
pub struct Widget(Rc<RefCell<Inner>>);

impl Widget {
    // браузер создаётся только при первой ссылке, чтобы зря не занимать память
    pub fn load(&self, app: &App, link: &str, volume: f32) -> Result<(), String> {
        let create = {
            let mut inner = self.0.borrow_mut();
            inner.pending = Some(format!(
                "player.load({}, {volume}, {})",
                serde_json::json!(link),
                app.get_shuffle()
            ));
            let create = inner.view.is_none() && !inner.building;
            inner.building |= create;
            create
        };
        if create {
            // во время создания крутятся сообщения Windows, поэтому RefCell не держим
            let built = build(app);
            let mut inner = self.0.borrow_mut();
            inner.building = false;
            let (view, context) = built?;
            inner.view = Some(view);
            inner.context = Some(context);
        }
        self.flush();
        Ok(())
    }

    pub fn is_ready(&self) -> bool {
        self.0.borrow().ready
    }

    pub fn booted(&self) {
        self.0.borrow_mut().ready = true;
        self.flush();
    }

    pub fn run(&self, script: &str) {
        let inner = self.0.borrow();
        if inner.ready {
            if let Some(view) = &inner.view {
                let _ = view.evaluate_script(script);
            }
        }
    }

    fn flush(&self) {
        let mut inner = self.0.borrow_mut();
        if !inner.ready || inner.view.is_none() {
            return;
        }
        if let Some(script) = inner.pending.take() {
            if let Some(view) = &inner.view {
                let _ = view.evaluate_script(&script);
            }
        }
    }
}

fn build(app: &App) -> Result<(WebView, WebContext), String> {
    let base = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    let mut context = WebContext::new(Some(PathBuf::from(base).join("sc-client").join("webview")));
    let ui = app.as_weak();
    let window = app.window().window_handle();
    let mut builder = WebViewBuilder::new_with_web_context(&mut context);
    // обход блокировки: весь трафик виджета идёт через локальный прокси
    if let Some(port) = crate::bypass::port() {
        builder = builder.with_proxy_config(ProxyConfig::Http(ProxyEndpoint {
            host: "127.0.0.1".into(),
            port: port.to_string(),
        }));
    }
    let view = builder
        .with_custom_protocol("sc".into(), |_, _| {
            Response::builder()
                .header("Content-Type", "text/html; charset=utf-8")
                .body(Cow::Borrowed(PAGE.as_bytes()))
                .unwrap()
        })
        .with_https_scheme(true)
        .with_url("sc://localhost/")
        .with_ipc_handler(move |request| {
            let body = request.into_body();
            let _ = ui.upgrade_in_event_loop(move |app| app.invoke_widget_message(body.into()));
        })
        .with_bounds(Rect {
            position: LogicalPosition::new(-3000, 0).into(),
            size: LogicalSize::new(600, 1200).into(),
        })
        .with_focused(false)
        .build_as_child(&window)
        .map_err(|e| format!("Не запустился WebView2: {e}"))?;
    Ok((view, context))
}
