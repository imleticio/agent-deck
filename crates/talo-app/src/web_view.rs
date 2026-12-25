//! The pages of the browser of the side panel: WebKit's own views, over the window at the place that iced
//! leaves them. iced draws under them, so they are hidden while something of the app goes there.
//!
//! [`App`](crate::App) decides, and says it with [`Order`]s; what a page does comes back as [`Report`]s.
//! Without a window, as in tests, nobody carries the orders out.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use iced::futures::Stream;
use iced::futures::channel::mpsc;
use iced::{Color, Rectangle};

use crate::Message;
use crate::side_panel::TabId;
use crate::side_panel::browser::Event;

/// The left edge of a page, which is the panel's: it is grabbed there.
pub const GRIP: f32 = 6.0;

/// Where a page goes on the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub tab: TabId,
    pub bounds: Rectangle,
    /// It is as wide as the window lets it, so it grows with it.
    pub stretches: bool,
    pub seen: bool,
}

/// What a page is told. The number of a request comes back in the reports of what it caused.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    Load { tab: TabId, request: u64, url: String },
    Back { tab: TabId, request: u64 },
    Forward { tab: TabId, request: u64 },
    Reload { tab: TabId, request: u64 },
    Stop { tab: TabId, request: u64 },
    /// The page to be seen, or none: the others are hidden, and go on.
    Show(Option<Place>),
    /// The keyboard is for the app again.
    TakeKeyboard,
    Close(TabId),
}

/// A page as WebKit has it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub url: Option<String>,
    pub title: String,
    pub loading: bool,
    /// From 0 to 1.
    pub progress: f32,
    pub back: bool,
    pub forward: bool,
    /// Its own color, for its place while it is hidden.
    pub background: Option<Color>,
}

/// A shortcut of the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    Address,
    Reload,
    Back,
    Forward,
}

impl Shortcut {
    /// Of a letter with only Cmd.
    pub fn of(letter: char) -> Option<Self> {
        match letter {
            'l' => Some(Self::Address),
            'r' => Some(Self::Reload),
            '[' => Some(Self::Back),
            ']' => Some(Self::Forward),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    State(State),
    /// The answer came and is being drawn: there is a page to see.
    Committed,
    /// What the app asked for ended without a page, and what was there stays; why, if there is something
    /// to say.
    Ended(Option<String>),
    /// `gone`: also what was there.
    Failed { url: Option<String>, reason: String, gone: bool },
    /// The page has the keyboard, or not any more.
    Keyboard(bool),
    Shortcut(Shortcut),
}

/// Whether a page may go to `url`: the web, and nothing of this computer.
pub fn is_allowed(url: &str) -> bool {
    let scheme = url.split(':').next().unwrap_or_default();
    url.contains("://") && ["http", "https"].iter().any(|web| scheme.eq_ignore_ascii_case(web))
        || url.eq_ignore_ascii_case("about:blank")
}

/// Why `host` did not load: `code` of `NSURLErrorDomain`; others say it as the system does.
pub fn reason(code: isize, host: &str, description: &str) -> String {
    match code {
        -1001 => format!("{host} took too long to respond"),
        -1003 | -1006 => format!("{host} could not be found"),
        -1004 => format!("{host} refused to connect"),
        -1005 => format!("{host} closed the connection"),
        -1009 => "There is no internet connection".into(),
        -1206..=-1200 => format!("{host} has no secure connection"),
        _ => description.to_owned(),
    }
}

static TOLD: Mutex<Option<mpsc::UnboundedSender<Message>>> = Mutex::new(None);

/// What the pages do, as they do it.
pub fn told() -> impl Stream<Item = Message> {
    let (sender, told) = mpsc::unbounded();
    *TOLD.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
    told
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tell(message: Message) {
    let told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(told) = &*told {
        let _ = told.unbounded_send(message);
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn report(tab: TabId, request: u64, report: Report) {
    tell(Message::Browser(Event::Told { tab, request, report }));
}

/// Only the last place of those in a row is worth going to.
fn without_steps(orders: Vec<Order>) -> Vec<Order> {
    let mut kept: Vec<Order> = Vec::new();
    for order in orders {
        if matches!((kept.last(), &order), (Some(Order::Show(_)), Order::Show(_))) {
            kept.pop();
        }
        kept.push(order);
    }
    kept
}

/// Carries `orders` out over `window`. On the main thread (iced's `window::run`).
#[cfg(target_os = "macos")]
pub(crate) fn obey(window: &dyn iced::window::Window, orders: Vec<Order>) {
    use iced::window::raw_window_handle::RawWindowHandle;

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: an AppKit window handle's `ns_view` is a live `NSView` while the handle is borrowed.
    let view = unsafe { appkit.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
    macos::obey(view, orders);
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn obey(_window: &dyn iced::window::Window, _orders: Vec<Order>) {}

/// The same over iced's view, for `examples/web_view.rs`. Off the main thread it does nothing.
#[cfg(target_os = "macos")]
pub fn obey_in(view: &objc2_app_kit::NSView, orders: Vec<Order>) {
    macos::obey(view, orders);
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::{Cell, RefCell};
    use std::ptr::null_mut;

    use block2::{DynBlock, RcBlock};
    use iced::keyboard::{self, Modifiers, key};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, NSObject, ProtocolObject};
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send, sel,
    };
    use objc2_app_kit::{
        NSAlert, NSAlertFirstButtonReturn, NSApplication, NSAutoresizingMaskOptions, NSColor, NSColorSpace,
        NSControlStateValueOn, NSEvent, NSEventModifierFlags, NSTextField, NSView, NSWindow,
        NSWindowOrderingMode,
    };
    use objc2_foundation::{
        NSDictionary, NSError, NSHTTPURLResponse, NSKeyValueObservingOptions,
        NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLErrorDomain, NSURLRequest,
        ns_string,
    };
    use objc2_web_kit::{
        WKFrameInfo, WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
        WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKPermissionDecision,
        WKSecurityOrigin, WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWindowFeatures,
    };

    use super::*;

    /// WebKit's own name does not have it, and some sites send away what they do not know.
    const AS_SAFARI: &str = "Version/26.0 Safari/605.1.15";

    const DOWNLOAD: &str = "This address is a download, and the browser of Talo does not save files";
    const OTHER_APP: &str = "This address is for another app, and Talo does not open it";
    const STOPPED: &str = "The page stopped working";

    /// `NSURLErrorCancelled`: another address was asked for, or `Stop`.
    const CANCELLED: isize = -999;
    /// `WebKitErrorFrameLoadInterruptedByPolicyChange`: what [`Guide`] refused.
    const REFUSED: isize = 102;

    thread_local! {
        /// The pages of the tabs. Nothing that WebKit calls touches it, so it is never borrowed twice.
        static PAGES: RefCell<HashMap<TabId, Page>> = RefCell::new(HashMap::new());
    }

    struct Page {
        /// Around the view: the inspector of WebKit opens in it, next to the page.
        frame: Retained<Frame>,
        view: Retained<View>,
        /// WebKit does not keep it alive.
        guide: Retained<Guide>,
        /// What of the view is observed.
        observed: Vec<&'static NSString>,
    }

    define_class!(
        // SAFETY: NSView has no rules that this breaks, and there is no `Drop`.
        #[unsafe(super(NSView))]
        #[thread_kind = MainThreadOnly]
        #[name = "TaloPageFrame"]
        struct Frame;

        impl Frame {
            /// The mouse on its left edge is for the edge of the panel, under it.
            #[unsafe(method_id(hitTest:))]
            fn hit(&self, point: NSPoint) -> Option<Retained<NSView>> {
                if point.x < self.frame().origin.x + f64::from(GRIP) {
                    None
                } else {
                    // SAFETY: NSView's own method, with its types.
                    unsafe { msg_send![super(self), hitTest: point] }
                }
            }
        }
    );

    define_class!(
        // SAFETY: each method calls the one it replaces where that is wanted, and there is no `Drop`.
        #[unsafe(super(WKWebView))]
        #[thread_kind = MainThreadOnly]
        #[name = "TaloPageView"]
        #[ivars = TabId]
        struct View;

        impl View {
            /// AppKit asks every view of the window, also those without the keyboard.
            #[unsafe(method(performKeyEquivalent:))]
            fn key(&self, event: &NSEvent) -> bool {
                has_keyboard(self)
                    && (self.shortcut(event)
                        // SAFETY: NSView's own method, with its types.
                        || unsafe { msg_send![super(self), performKeyEquivalent: event] })
            }

            #[unsafe(method(becomeFirstResponder))]
            fn enter(&self) -> bool {
                // SAFETY: NSResponder's own method, with its types.
                let entered: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
                if entered {
                    self.report(Report::Keyboard(true));
                }
                entered
            }

            #[unsafe(method(resignFirstResponder))]
            fn leave(&self) -> bool {
                // SAFETY: NSResponder's own method, with its types.
                let left: bool = unsafe { msg_send![super(self), resignFirstResponder] };
                if left {
                    self.report(Report::Keyboard(false));
                }
                left
            }

            /// What has the keyboard gets the moves of the mouse over the whole window: without them iced
            /// would not know what the pointer is on.
            #[unsafe(method(mouseMoved:))]
            fn moved(&self, event: &NSEvent) {
                if has_keyboard(self)
                    && let Some(window) = self.window()
                    && let Some(content) = window.contentView()
                {
                    content.mouseMoved(event);
                }
                // SAFETY: NSResponder's own method, with its types.
                unsafe { msg_send![super(self), mouseMoved: event] }
            }
        }
    );

    impl View {
        fn new(main_thread: MainThreadMarker, tab: TabId, frame: NSRect) -> Retained<Self> {
            // SAFETY: plain setters of a new configuration, on the main thread. Its data store is the app's
            // own, so logins last; nothing of the app is given to the pages.
            let configuration = unsafe { WKWebViewConfiguration::new(main_thread) };
            // Another window opens in the same view, so only a click may ask for it: a frame would
            // otherwise take the whole page away.
            unsafe { configuration.preferences().setJavaScriptCanOpenWindowsAutomatically(false) };
            unsafe { configuration.setApplicationNameForUserAgent(Some(&NSString::from_str(AS_SAFARI))) };
            let this = Self::alloc(main_thread).set_ivars(tab);
            // SAFETY: WKWebView's own `init`, with its types.
            unsafe { msg_send![super(this), initWithFrame: frame, configuration: &*configuration] }
        }

        /// These go with whatever was asked for last.
        fn report(&self, what: Report) {
            report(*self.ivars(), u64::MAX, what);
        }

        /// Whether it was one of the app or of the browser: they go before those of the page.
        fn shortcut(&self, event: &NSEvent) -> bool {
            let app = NSApplication::sharedApplication(self.mtm());
            if app.mainMenu().is_some_and(|menu| menu.performKeyEquivalent(event)) {
                return true;
            }
            let Some((letter, modifiers)) = pressed(event) else {
                return false;
            };
            let edit = match (letter, modifiers) {
                ('c', Modifiers::COMMAND) => Some(sel!(copy:)),
                ('x', Modifiers::COMMAND) => Some(sel!(cut:)),
                ('v', Modifiers::COMMAND) => Some(sel!(paste:)),
                ('a', Modifiers::COMMAND) => Some(sel!(selectAll:)),
                ('z', Modifiers::COMMAND) => Some(sel!(undo:)),
                ('z', _) if modifiers == Modifiers::COMMAND | Modifiers::SHIFT => Some(sel!(redo:)),
                _ => None,
            };
            if let Some(edit) = edit {
                // There is no `Edit` in the menu that would send them.
                // SAFETY: AppKit's actions, which take the sender, sent to what has the keyboard.
                return unsafe { app.sendAction_to_from(edit, None, Some(self)) };
            }
            let of_page = Shortcut::of(letter).filter(|_| modifiers == Modifiers::COMMAND);
            let letter = keyboard::Key::Character(letter.to_string().into());
            let unknown = key::Physical::Unidentified(key::NativeCode::Unidentified);
            let of_app = crate::command_shortcut(&letter, unknown, modifiers);
            // Held, a key repeats: each press acts once.
            let once = !event.isARepeat();
            match (of_app, of_page) {
                (Some(message), _) if once => tell(message),
                (None, Some(shortcut)) if once => self.report(Report::Shortcut(shortcut)),
                (None, None) => return false,
                _ => {}
            }
            true
        }
    }

    /// The letter of a shortcut, in lower case, and what is held with it.
    fn pressed(event: &NSEvent) -> Option<(char, Modifiers)> {
        let flags = event.modifierFlags();
        let modifiers = [
            (NSEventModifierFlags::Command, Modifiers::COMMAND),
            (NSEventModifierFlags::Option, Modifiers::ALT),
            (NSEventModifierFlags::Shift, Modifiers::SHIFT),
            (NSEventModifierFlags::Control, Modifiers::CTRL),
        ]
        .into_iter()
        .filter(|(flag, _)| flags.contains(*flag))
        .fold(Modifiers::empty(), |all, (_, modifier)| all | modifier);
        // With Cmd, a keyboard of another alphabet gives a latin letter only in the second one.
        let texts = [event.charactersIgnoringModifiers(), event.characters()];
        let letter = texts.into_iter().flatten().find_map(|text| {
            let letter = text.to_string().chars().next()?;
            letter.is_ascii_graphic().then(|| letter.to_ascii_lowercase())
        })?;
        modifiers.command().then_some((letter, modifiers))
    }

    /// Whether `view`, or something in it, has the keyboard of its window.
    fn has_keyboard(view: &NSView) -> bool {
        let responder = view.window().and_then(|window| window.firstResponder());
        let inside = responder.and_then(|responder| responder.downcast::<NSView>().ok());
        inside.is_some_and(|inside| inside.isDescendantOf(view))
    }

    #[derive(Debug)]
    struct Way {
        tab: TabId,
        /// The last thing asked for.
        request: Cell<u64>,
        /// There is a page to see.
        committed: Cell<bool>,
        /// The address of that page.
        here: RefCell<Option<String>>,
        /// What the app asked for last, and did not end.
        asked: RefCell<Option<Retained<WKNavigation>>>,
        /// Why the last address was refused.
        refused: Cell<Option<&'static str>>,
        /// The page may not ask any more, until the app goes somewhere: it could load itself again.
        silent: Cell<bool>,
        /// The question of the page on the window.
        asking: RefCell<Option<Retained<NSWindow>>>,
    }

    define_class!(
        // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "TaloPageGuide"]
        #[ivars = Way]
        struct Guide;

        impl Guide {
            #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
            fn observed(
                &self,
                _key: Option<&NSString>,
                object: Option<&AnyObject>,
                _change: Option<&NSDictionary>,
                _context: *mut std::ffi::c_void,
            ) {
                if let Some(view) = object.and_then(|object| object.downcast_ref::<WKWebView>()) {
                    self.report(Report::State(self.state(view)));
                }
            }
        }

        // SAFETY: no more than what NSObject does.
        unsafe impl NSObjectProtocol for Guide {}

        // SAFETY: the types are the protocol's, and each handler is called once.
        unsafe impl WKNavigationDelegate for Guide {
            #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
            fn may_go(
                &self,
                _view: &WKWebView,
                action: &WKNavigationAction,
                answer: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
            ) {
                // SAFETY: plain getters on the main thread.
                let (frame, url) = unsafe { (action.targetFrame(), address_of(&action.request())) };
                // SAFETY: idem.
                let inner = frame.is_some_and(|frame| unsafe { !frame.isMainFrame() });
                let allowed = is_allowed(&url) || inner && url.eq_ignore_ascii_case("about:srcdoc");
                let download = action.respondsToSelector(sel!(shouldPerformDownload))
                    // SAFETY: it has the getter.
                    && unsafe { action.shouldPerformDownload() };
                if !inner {
                    let why = if download { DOWNLOAD } else { OTHER_APP };
                    self.ivars().refused.set((!allowed || download).then_some(why));
                }
                answer.call((if allowed && !download {
                    WKNavigationActionPolicy::Allow
                } else {
                    WKNavigationActionPolicy::Cancel
                },));
            }

            #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
            fn may_show(
                &self,
                _view: &WKWebView,
                response: &WKNavigationResponse,
                answer: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
            ) {
                // SAFETY: plain getters on the main thread.
                let (shows, main, reply) = unsafe {
                    (response.canShowMIMEType(), response.isForMainFrame(), response.response())
                };
                let file = reply.downcast::<NSHTTPURLResponse>().ok().and_then(|reply| {
                    reply.valueForHTTPHeaderField(ns_string!("Content-Disposition"))
                });
                let file = file.is_some_and(|how| {
                    how.to_string().trim_start().to_ascii_lowercase().starts_with("attachment")
                });
                if main && (file || !shows) {
                    self.ivars().refused.set(Some(DOWNLOAD));
                }
                answer.call((if shows && !file {
                    WKNavigationResponsePolicy::Allow
                } else {
                    WKNavigationResponsePolicy::Cancel
                },));
            }

            #[unsafe(method(webView:didCommitNavigation:))]
            fn committed(&self, view: &WKWebView, _navigation: Option<&WKNavigation>) {
                self.ivars().committed.set(true);
                self.ivars().here.replace(state(view).url);
                self.report(Report::Committed);
                self.report(Report::State(self.state(view)));
            }

            #[unsafe(method(webView:didFinishNavigation:))]
            fn finished(&self, view: &WKWebView, _navigation: Option<&WKNavigation>) {
                self.report(Report::State(self.state(view)));
            }

            #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
            fn failed(&self, view: &WKWebView, navigation: Option<&WKNavigation>, error: &NSError) {
                self.report(Report::State(self.state(view)));
                let asked = self.ivars().asked.borrow().as_deref().map(std::ptr::from_ref);
                // Not one of the page, nor one that the app left for another.
                let ours = asked.is_some() && asked == navigation.map(std::ptr::from_ref);
                let refused = self.ivars().refused.take();
                // SAFETY: a constant.
                let network = &*error.domain() == unsafe { NSURLErrorDomain };
                let url = failing(error);
                let reason = match error.code() {
                    CANCELLED if network => {
                        if ours {
                            self.report(Report::Ended(None));
                        }
                        return;
                    }
                    REFUSED if !network => match refused {
                        // Over a page, a link that is not followed leaves it as it is.
                        Some(refused) if !self.ivars().committed.get() => refused.to_owned(),
                        _ => {
                            if ours {
                                self.report(Report::Ended(refused.map(str::to_owned)));
                            }
                            return;
                        }
                    },
                    code => {
                        let host = url.as_deref().and_then(crate::side_panel::browser::host);
                        let host = host.unwrap_or_else(|| "The server".into());
                        let code = if network { code } else { 0 };
                        reason(code, &host, &error.localizedDescription().to_string())
                    }
                };
                self.report(Report::Failed { url, reason, gone: false });
            }

            #[unsafe(method(webViewWebContentProcessDidTerminate:))]
            fn stopped(&self, view: &WKWebView) {
                self.ivars().committed.set(false);
                let url = state(view).url;
                self.report(Report::Failed { url, reason: STOPPED.into(), gone: true });
            }
        }

        // SAFETY: the types are the protocol's, and each handler is called once.
        unsafe impl WKUIDelegate for Guide {
            /// What asks for another window opens in the same view.
            #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
            fn another(
                &self,
                view: &WKWebView,
                _configuration: &WKWebViewConfiguration,
                action: &WKNavigationAction,
                _features: &WKWindowFeatures,
            ) -> Option<Retained<WKWebView>> {
                // SAFETY: a plain getter on the main thread.
                let request = unsafe { action.request() };
                let url = address_of(&request);
                if is_allowed(&url) && !url.eq_ignore_ascii_case("about:blank") {
                    // SAFETY: a request of WebKit itself.
                    unsafe { view.loadRequest(&request) };
                }
                None
            }

            #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
            fn alert(
                &self,
                view: &WKWebView,
                message: &NSString,
                frame: &WKFrameInfo,
                answer: &DynBlock<dyn Fn()>,
            ) {
                let answer = answer.copy();
                self.ask(view, message, frame, None, false, move |_, _| answer.call(()));
            }

            #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
            fn confirm(
                &self,
                view: &WKWebView,
                message: &NSString,
                frame: &WKFrameInfo,
                answer: &DynBlock<dyn Fn(Bool)>,
            ) {
                let answer = answer.copy();
                self.ask(view, message, frame, None, true, move |yes, _| answer.call((Bool::new(yes),)));
            }

            #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
            fn prompt(
                &self,
                view: &WKWebView,
                message: &NSString,
                text: Option<&NSString>,
                frame: &WKFrameInfo,
                answer: &DynBlock<dyn Fn(*mut NSString)>,
            ) {
                let answer = answer.copy();
                let text = text.unwrap_or(ns_string!(""));
                self.ask(view, message, frame, Some(text), true, move |yes, text| {
                    let text = text.filter(|_| yes);
                    let text = text.as_deref().map_or(null_mut(), |text| {
                        std::ptr::from_ref::<NSString>(text).cast_mut()
                    });
                    answer.call((text,));
                });
            }

            #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
            fn camera(
                &self,
                _view: &WKWebView,
                _origin: &WKSecurityOrigin,
                _frame: &WKFrameInfo,
                _what: WKMediaCaptureType,
                answer: &DynBlock<dyn Fn(WKPermissionDecision)>,
            ) {
                answer.call((WKPermissionDecision::Deny,));
            }
        }
    );

    impl Guide {
        fn new(main_thread: MainThreadMarker, tab: TabId) -> Retained<Self> {
            let this = Self::alloc(main_thread).set_ivars(Way {
                tab,
                request: Cell::new(0),
                committed: Cell::new(false),
                here: RefCell::new(None),
                asked: RefCell::new(None),
                refused: Cell::new(None),
                silent: Cell::new(false),
                asking: RefCell::new(None),
            });
            // SAFETY: NSObject's `init`.
            unsafe { msg_send![super(this), init] }
        }

        /// What `view` has. While another page is on its way WebKit gives the address of that one, which
        /// would be over what this one draws: it is only given if it is of the same site.
        fn state(&self, view: &WKWebView) -> State {
            let mut state = state(view);
            if self.ivars().committed.get() {
                let mut here = self.ivars().here.borrow_mut();
                if state.loading && !same_site(here.as_deref(), state.url.as_deref()) {
                    state.url.clone_from(&here);
                } else {
                    here.clone_from(&state.url);
                }
            }
            state
        }

        fn report(&self, what: Report) {
            report(self.ivars().tab, self.ivars().request.get(), what);
        }

        /// Shows on the window what the page asks, with a field if it wants some `text`, and gives the
        /// answer to `then`. A page that is not seen, or may not ask any more, has `Cancel` for an answer.
        fn ask(
            &self,
            view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            text: Option<&NSString>,
            cancels: bool,
            then: impl Fn(bool, Option<Retained<NSString>>) + 'static,
        ) {
            let window = view.window().filter(|_| !view.isHiddenOrHasHiddenAncestor());
            let busy = self.ivars().silent.get() || self.ivars().asking.borrow().is_some();
            let Some(window) = window.filter(|_| !busy) else {
                return then(false, None);
            };
            let main_thread = self.mtm();
            let alert = NSAlert::new(main_thread);
            // SAFETY: plain getters on the main thread.
            let host = unsafe { frame.securityOrigin().host() }.to_string();
            let who = if host.is_empty() { "This page".into() } else { host };
            alert.setMessageText(&NSString::from_str(&format!("{who} says")));
            alert.setInformativeText(message);
            alert.addButtonWithTitle(ns_string!("OK"));
            if cancels {
                alert.addButtonWithTitle(ns_string!("Cancel"));
            }
            alert.setShowsSuppressionButton(true);
            if let Some(button) = alert.suppressionButton() {
                button.setTitle(ns_string!("Do not let this page ask again"));
            }
            let field = text.map(|text| {
                let field = NSTextField::textFieldWithString(text, main_thread);
                field.setFrameSize(NSSize::new(230.0, 24.0));
                alert.setAccessoryView(Some(&field));
                // SAFETY: the window of the alert, which has the field in it.
                alert.window().setInitialFirstResponder(Some(&field));
                field
            });
            let guide = self.retain();
            let asked = alert.clone();
            let ended = RcBlock::new(move |button| {
                // Whatever happens next, it may ask again.
                guide.ivars().asking.take();
                let suppressed = asked.suppressionButton();
                let suppressed = suppressed.is_some_and(|it| it.state() == NSControlStateValueOn);
                guide.ivars().silent.set(suppressed);
                then(button == NSAlertFirstButtonReturn, field.as_ref().map(|field| field.stringValue()));
            });
            self.ivars().asking.replace(Some(alert.window()));
            alert.beginSheetModalForWindow_completionHandler(&window, Some(&ended));
        }
    }

    fn same_site(one: Option<&str>, other: Option<&str>) -> bool {
        let site = |url: Option<&str>| url::Url::parse(url?).ok().map(|url| url.origin());
        site(one).is_some_and(|one| Some(one) == site(other))
    }

    fn address_of(request: &NSURLRequest) -> String {
        let url = request.URL().and_then(|url| url.absoluteString());
        url.map(|url| url.to_string()).unwrap_or_default()
    }

    /// The address that `error` is about.
    fn failing(error: &NSError) -> Option<String> {
        let url = error.userInfo().objectForKey(ns_string!("NSErrorFailingURLKey"))?;
        Some(url.downcast::<NSURL>().ok()?.absoluteString()?.to_string())
    }

    fn state(view: &WKWebView) -> State {
        // SAFETY: plain getters on the main thread.
        unsafe {
            State {
                url: view.URL().and_then(|url| url.absoluteString()).map(|url| url.to_string()),
                title: view.title().map(|title| title.to_string()).unwrap_or_default(),
                loading: view.isLoading(),
                progress: view.estimatedProgress() as f32,
                back: view.canGoBack(),
                forward: view.canGoForward(),
                // Since macOS 12.
                background: view
                    .respondsToSelector(sel!(underPageBackgroundColor))
                    .then(|| view.underPageBackgroundColor())
                    .and_then(|color| plain(&color)),
            }
        }
    }

    fn plain(color: &NSColor) -> Option<Color> {
        let color = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
        let [red, green, blue] = [color.redComponent(), color.greenComponent(), color.blueComponent()];
        Some(Color::from_rgb(red as f32, green as f32, blue as f32))
    }

    impl Page {
        fn new(main_thread: MainThreadMarker, over: &NSView, tab: TabId) -> Self {
            // Any size but none: what is hidden is laid out too.
            let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(540.0, 700.0));
            // SAFETY: NSView's own `init`, with its types.
            let frame: Retained<Frame> = unsafe {
                msg_send![super(Frame::alloc(main_thread).set_ivars(())), initWithFrame: bounds]
            };
            let view = View::new(main_thread, tab, bounds);
            let guide = Guide::new(main_thread, tab);
            view.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            let mut observed = vec![ns_string!("URL"), ns_string!("title"), ns_string!("loading")];
            observed.extend([ns_string!("estimatedProgress"), ns_string!("canGoBack"), ns_string!("canGoForward")]);
            if view.respondsToSelector(sel!(underPageBackgroundColor)) {
                observed.push(ns_string!("underPageBackgroundColor"));
            }
            // SAFETY: plain setters on the main thread. `guide` lives as long as the page, which takes it off
            // the view in `close`; the keys can be observed, and nothing goes with them.
            unsafe {
                view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*guide)));
                view.setUIDelegate(Some(ProtocolObject::from_ref(&*guide)));
                view.setAllowsBackForwardNavigationGestures(true);
                view.setAllowsMagnification(true);
                // Since macOS 13.3.
                if view.respondsToSelector(sel!(setInspectable:)) {
                    view.setInspectable(true);
                }
                for key in &observed {
                    let options = NSKeyValueObservingOptions::empty();
                    view.addObserver_forKeyPath_options_context(&guide, key, options, null_mut());
                }
            }
            frame.addSubview(&view);
            frame.setHidden(true);
            over.addSubview_positioned_relativeTo(&frame, NSWindowOrderingMode::Above, None);
            Self { frame, view, guide, observed }
        }

        fn ask_for(&self, request: u64) {
            self.guide.ivars().request.set(request);
            self.guide.ivars().refused.set(None);
            self.guide.ivars().asked.replace(None);
        }

        /// Hides it; the keyboard it had is for iced's view.
        fn hide(&self, over: &NSView) {
            if !self.frame.isHidden() {
                self.leave_keyboard(over);
                self.frame.setHidden(true);
            }
        }

        fn leave_keyboard(&self, over: &NSView) {
            if has_keyboard(&self.frame)
                && let Some(window) = over.window()
            {
                window.makeFirstResponder(Some(over));
            }
        }

        fn show(&self, over: &NSView, place: &Place) {
            let bounds = place.bounds;
            let [x, y, width, height] =
                [bounds.x, bounds.y, bounds.width, bounds.height].map(|it| f64::from(it.round()));
            let y = if over.isFlipped() { y } else { over.bounds().size.height - y - height };
            let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width.max(1.0), height.max(1.0)));
            // iced puts it in its place a moment after the window has another size.
            let sideways = if place.stretches {
                NSAutoresizingMaskOptions::ViewWidthSizable
            } else {
                NSAutoresizingMaskOptions::ViewMinXMargin
            };
            self.frame.setAutoresizingMask(sideways | NSAutoresizingMaskOptions::ViewHeightSizable);
            if self.frame.frame() != frame {
                self.frame.setFrame(frame);
            }
            if self.frame.isHidden() {
                self.frame.setHidden(false);
            }
        }

        fn close(self, over: &NSView) {
            self.leave_keyboard(over);
            if let Some(question) = self.guide.ivars().asking.take()
                && let Some(window) = question.sheetParent()
            {
                // It is answered with `Cancel`.
                window.endSheet(&question);
            }
            // SAFETY: plain calls on the main thread; each key was observed once by `guide`.
            unsafe {
                for key in &self.observed {
                    self.view.removeObserver_forKeyPath(&self.guide, key);
                }
                self.view.stopLoading();
                self.view.setNavigationDelegate(None);
                self.view.setUIDelegate(None);
            }
            self.frame.removeFromSuperview();
        }
    }

    pub(super) fn obey(over: &NSView, orders: Vec<Order>) {
        let Some(main_thread) = MainThreadMarker::new() else {
            return;
        };
        for order in without_steps(orders) {
            PAGES.with_borrow_mut(|pages| obey_one(main_thread, over, pages, order));
        }
    }

    fn obey_one(
        main_thread: MainThreadMarker,
        over: &NSView,
        pages: &mut HashMap<TabId, Page>,
        order: Order,
    ) {
        match order {
            Order::Load { tab, request, url } => {
                let page = pages.entry(tab).or_insert_with(|| Page::new(main_thread, over, tab));
                page.ask_for(request);
                page.guide.ivars().silent.set(false);
                // The last door: whatever asked for it.
                let url = Some(url).filter(|url| is_allowed(url));
                if let Some(url) = url.and_then(|url| NSURL::URLWithString(&NSString::from_str(&url))) {
                    // SAFETY: a request of its own, on the main thread.
                    let asked = unsafe { page.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
                    page.guide.ivars().asked.replace(asked);
                }
            }
            Order::Back { tab, request } | Order::Forward { tab, request } | Order::Reload { tab, request } => {
                let Some(page) = pages.get(&tab) else {
                    return;
                };
                page.ask_for(request);
                page.guide.ivars().silent.set(false);
                // SAFETY: plain calls on the main thread; without a page to go to they do nothing.
                unsafe {
                    match order {
                        Order::Back { .. } => page.view.goBack(),
                        Order::Forward { .. } => page.view.goForward(),
                        _ => page.view.reload(),
                    }
                };
            }
            Order::Stop { tab, request } => {
                if let Some(page) = pages.get(&tab) {
                    page.ask_for(request);
                    // SAFETY: a plain call on the main thread.
                    unsafe { page.view.stopLoading() };
                }
            }
            Order::Show(place) => {
                let seen = place.filter(|place| place.seen);
                for (tab, page) in &*pages {
                    match &seen {
                        Some(place) if place.tab == *tab => page.show(over, place),
                        _ => page.hide(over),
                    }
                }
                // One that loads is laid out for where it will be.
                if let Some(place) = place.filter(|place| !place.seen)
                    && let Some(page) = pages.get(&place.tab)
                    && !page.guide.ivars().committed.get()
                {
                    let size = NSSize::new(place.bounds.width.into(), place.bounds.height.into());
                    page.frame.setFrameSize(size);
                }
            }
            Order::TakeKeyboard => {
                for page in pages.values() {
                    page.leave_keyboard(over);
                }
            }
            Order::Close(tab) => {
                if let Some(page) = pages.remove(&tab) {
                    page.close(over);
                }
            }
        }
    }
}
