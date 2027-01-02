//! The tab bar on the Touch Bar of the MacBook Pros that have one.
//!
//! Slint can't draw there, so this is the `TabBar` of `ui/tabs.slint` again in
//! Core Animation: the same boxes, slide, timings and curves. It only shows
//! what `AppWindow.touch-bar` says and reports taps; the pages themselves
//! change in Slint. The Touch Bar is always black, so it always wears the dark
//! theme.

use std::cell::{Cell, OnceCell, RefCell};
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSCustomTouchBarItem, NSEvent, NSTouchBar, NSTouchBarItem, NSTouchPhase, NSTouchTypeMask, NSView,
};
use objc2_core_foundation::{CFArray, CFData, CFRetained, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGColor;
use objc2_core_text::{CTFont, CTFontDescriptor, CTFontManagerCreateFontDescriptorsFromData, CTFontUIFontType};
use objc2_foundation::{NSArray, NSNumber, NSObjectNSKeyValueCoding, NSObjectProtocol, NSSet, NSString};
use objc2_quartz_core::{
    CABasicAnimation, CACurrentMediaTime, CAKeyframeAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATextLayer, CATransaction,
    kCAAlignmentCenter, kCAFillModeBackwards, kCATruncationEnd,
};
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{ComponentHandle, Model, ModelRc, SharedString};

use super::{AppWindow, TouchBarNav, with_app};

const SERIF: &[u8] = include_bytes!("../../ui/fonts/InstrumentSerif-Regular.ttf");
const ATKINSON: &[u8] = include_bytes!("../../ui/fonts/AtkinsonHyperlegibleNext-Regular.ttf");
const OPENDYSLEXIC: &[u8] = include_bytes!("../../ui/fonts/OpenDyslexic-Regular.otf");
const ITEM: &str = "io.github.avxadvanced.lyra.pages";

/// The Touch Bar's height, and what the boxes fill of it.
const HEIGHT: CGFloat = 30.0;
const PAD: CGFloat = 2.0;
const FONT_SIZE: CGFloat = 17.0;
/// Between the two boxes, at least.
const GAP: CGFloat = 12.0;

// `Theme` in the dark
const INK_RAISED: u32 = 0x1b1712;
const RULE: u32 = 0x2f2921;
const NEUTRAL: u32 = 0x342f28;
const BONE: u32 = 0xebe3d2;
const BONE_DIM: u32 = 0x9d927f;
const ON_ACCENT: u32 = 0x14110d;

/// How a change plays out: `(seconds, seconds before it starts, curve)`.
#[derive(Clone, Copy)]
struct Motion(f64, f64, [f32; 4]);

const LINEAR: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const SLIDE: [f32; 4] = [0.2, 0.9, 0.25, 1.0];
const HOP: [f32; 4] = [0.3, 1.35, 0.5, 1.0];
const POP: [f32; 4] = [0.3, 1.5, 0.5, 1.0];
const NONE: Motion = Motion(0.0, 0.0, LINEAR);

/// Puts the tab bar on the Touch Bar and keeps it in step with the window's.
pub fn connect(ui: &AppWindow) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let view = NavView::new(mtm);
    view.show(ui.get_touch_bar());

    let weak = ui.as_weak();
    let shown = view.clone();
    ui.on_touch_bar_changed(move || {
        if let Some(ui) = weak.upgrade() {
            shown.show(ui.get_touch_bar());
        }
    });

    // there's no native window until the event loop runs
    let weak = ui.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(window) = ui.window().winit_window().await else { return };
        let Ok(handle) = window.window_handle() else { return };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return };
        // SAFETY: winit's view, alive as long as `window`, on the main thread
        let content: &NSView = unsafe { handle.ns_view.cast().as_ref() };
        if let Some(window) = content.window() {
            window.setTouchBar(Some(&touch_bar(&view, mtm)));
        }
    });
}

fn touch_bar(view: &NavView, mtm: MainThreadMarker) -> Retained<NSTouchBar> {
    let id = NSString::from_str(ITEM);
    let item = NSCustomTouchBarItem::initWithIdentifier(NSCustomTouchBarItem::alloc(mtm), &id);
    item.setView(view);
    let bar = NSTouchBar::new(mtm);
    let item: Retained<NSTouchBarItem> = item.into_super();
    bar.setTemplateItems(&NSSet::from_retained_slice(&[item]));
    bar.setDefaultItemIdentifiers(&NSArray::from_retained_slice(&[id]));
    bar
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Main,
    Sub,
}

struct Tab {
    /// Dim preview of the selector under a finger, as under the pointer.
    glow: Retained<CALayer>,
    label: Retained<CATextLayer>,
    dot: Retained<CALayer>,
    text_width: CGFloat,
    x: CGFloat,
    width: CGFloat,
}

/// One of the two boxes.
struct Row {
    frame: Retained<CALayer>,
    selector: Retained<CALayer>,
    labels: Vec<SharedString>,
    tabs: Vec<Tab>,
    /// Left edge of the box, once it has arrived.
    x: CGFloat,
    width: CGFloat,
}

impl Row {
    fn new(root: &CALayer) -> Self {
        let frame = CALayer::new();
        let selector = CALayer::new();
        still(|| {
            frame.setCornerRadius(7.0);
            selector.setCornerRadius(5.0);
            frame.addSublayer(&selector);
            root.addSublayer(&frame);
        });
        Self { frame, selector, labels: Vec::new(), tabs: Vec::new(), x: 0.0, width: 0.0 }
    }

    fn set_labels(&mut self, labels: Vec<SharedString>, font: &CTFont) {
        for tab in self.tabs.drain(..) {
            tab.glow.removeFromSuperlayer();
            tab.label.removeFromSuperlayer();
            tab.dot.removeFromSuperlayer();
        }
        still(|| {
            for text in &labels {
                let glow = CALayer::new();
                glow.setCornerRadius(5.0);
                glow.setBackgroundColor(Some(&color(BONE, 0.07)));
                glow.setOpacity(0.0);
                let label = CATextLayer::new();
                // SAFETY: a CTFont and an NSString are what these take
                unsafe {
                    label.setFont(Some(font));
                    label.setString(Some(&NSString::from_str(text)));
                    label.setAlignmentMode(kCAAlignmentCenter);
                    label.setTruncationMode(kCATruncationEnd);
                }
                label.setFontSize(FONT_SIZE);
                label.setContentsScale(2.0);
                label.setForegroundColor(Some(&color(BONE_DIM, 1.0)));
                let dot = CALayer::new();
                dot.setOpacity(0.0);
                self.frame.addSublayer(&glow);
                self.frame.addSublayer(&label);
                self.frame.addSublayer(&dot);
                let text_width = label.preferredFrameSize().width.ceil();
                self.tabs.push(Tab { glow, label, dot, text_width, x: 0.0, width: 0.0 });
            }
        });
        self.labels = labels;
    }

    /// Sizes every tab for its label, or all alike if `even`. When `room` is
    /// short the space around the labels shrinks first, then the labels.
    fn size(&mut self, room: CGFloat, even: bool) {
        let room = room - PAD * 2.0;
        let texts: Vec<CGFloat> = self.tabs.iter().map(|t| t.text_width).collect();
        let mut x = PAD;
        for (tab, width) in self.tabs.iter_mut().zip(tab_widths(&texts, room, even)) {
            tab.x = x;
            tab.width = width;
            x += width;
        }
        self.width = x + PAD;
    }

    fn hit(&self, x: CGFloat) -> Option<usize> {
        self.tabs.iter().position(|t| (self.x + t.x..self.x + t.x + t.width).contains(&x))
    }
}

fn tab_widths(texts: &[CGFloat], room: CGFloat, even: bool) -> Vec<CGFloat> {
    let count = texts.len().max(1) as CGFloat;
    let widest = texts.iter().copied().fold(0.0, CGFloat::max) + 24.0;
    if even && widest * count <= room {
        return vec![widest; texts.len()];
    }
    let text: CGFloat = texts.iter().sum();
    let pad = ((room - text) / count).clamp(8.0, 26.0);
    let squeeze = (room / (text + pad * count).max(1.0)).min(1.0);
    texts.iter().map(|t| (t + pad) * squeeze).collect()
}

struct Bar {
    root: Retained<CALayer>,
    main: Row,
    sub: Row,
    /// What the sub box shows. Like `shown-sub` in tabs.slint it keeps the
    /// outgoing tabs while they fade.
    shown_sub: i32,
    /// The font the labels are in, and its number in [`TouchBarNav`].
    font: Option<(i32, CFRetained<CTFont>)>,
    pressed: Option<(Level, usize)>,
    width: CGFloat,
}

impl Bar {
    fn new(root: Retained<CALayer>) -> Self {
        let main = Row::new(&root);
        let sub = Row::new(&root);
        still(|| {
            main.frame.setBorderWidth(1.0);
            sub.frame.setOpacity(0.0);
            // held by its right edge, which stays put when its width changes
            sub.frame.setAnchorPoint(CGPoint::new(1.0, 0.5));
        });
        Self { root, main, sub, shown_sub: 0, font: None, pressed: None, width: 0.0 }
    }

    /// Shows `nav`, moving there if `animated`.
    fn show(&mut self, nav: &TouchBarNav, animated: bool) {
        let split = nav.subs.row_count() > 0;
        let refont = self.font.as_ref().is_none_or(|(number, _)| *number != nav.font);
        if refont {
            self.font = font(nav.font).map(|font| (nav.font, font));
        }
        let Some((_, font)) = self.font.clone() else { return };
        let tabs = strings(&nav.tabs);
        if refont || tabs != self.main.labels {
            self.main.set_labels(tabs, &font);
        }
        // relabelled in the new font even while hidden
        let subs = if split { strings(&nav.subs) } else { self.sub.labels.clone() };
        if refont || subs != self.sub.labels {
            self.sub.set_labels(subs, &font);
        }
        if split {
            self.shown_sub = nav.sub;
        }

        self.main.size(self.width, !nav.fit);
        self.sub.size(self.width - self.main.width - GAP, false);
        self.main.x = if split { 0.0 } else { ((self.width - self.main.width) / 2.0).max(0.0) };
        self.sub.x = self.width - self.sub.width;

        let animated = animated && !nav.reduce_motion;
        let motion = |on: bool, seconds, delay, curve| if on { Motion(seconds, delay, curve) } else { NONE };
        let wait = |seconds| if split { seconds } else { 0.0 };

        let slide = motion(animated, 0.42, 0.0, SLIDE);
        place(&self.main.frame, self.main.x, self.main.width, slide);
        let shown = if split { 1.0 } else { 0.0 };
        change(&self.main.frame, &["backgroundColor", "borderColor"], motion(animated, 0.28, 0.0, LINEAR), || {
            self.main.frame.setBackgroundColor(Some(&color(INK_RAISED, shown)));
            self.main.frame.setBorderColor(Some(&color(RULE, shown)));
        });
        let away = if split { 0.0 } else { 28.0 };
        place(&self.sub.frame, self.sub.x + away, self.sub.width, motion(animated, 0.42, wait(0.08), SLIDE));
        change(&self.sub.frame, &["opacity"], motion(animated, 0.24, wait(0.12), LINEAR), || {
            self.sub.frame.setOpacity(shown as f32);
        });

        let accent = slint_color(nav.accent);
        let dot_color = slint_color(nav.dot_color);
        let rows = [
            (Level::Main, &self.main, nav.current, nav.dot, &accent, ON_ACCENT),
            (Level::Sub, &self.sub, self.shown_sub, nav.sub_dot, &color(NEUTRAL, 1.0), BONE),
        ];
        for (level, row, selected, dot, fill, active) in rows {
            if let Some(tab) = usize::try_from(selected).ok().and_then(|i| row.tabs.get(i)) {
                hop(&row.selector, (tab.x, tab.width), (PAD, row.width - PAD), if animated { 0.32 } else { 0.0 });
            }
            // another accent shows at once, as in the window
            still(|| row.selector.setBackgroundColor(Some(fill)));
            for (i, tab) in row.tabs.iter().enumerate() {
                let is_active = i as i32 == selected;
                let touched = self.pressed == Some((level, i));
                let text_height = tab.label.preferredFrameSize().height.ceil();
                still(|| {
                    tab.glow.setFrame(rect(tab.x, PAD, tab.width, HEIGHT - PAD * 2.0));
                    let margin = ((tab.width - tab.text_width) / 2.0).clamp(0.0, 4.0);
                    tab.label.setFrame(rect(
                        tab.x + margin,
                        ((HEIGHT - text_height) / 2.0).round(),
                        tab.width - margin * 2.0,
                        text_height,
                    ));
                });
                change(&tab.glow, &["opacity"], motion(animated, 0.14, 0.0, LINEAR), || {
                    tab.glow.setOpacity(if touched && !is_active { 1.0 } else { 0.0 });
                });
                change(&tab.label, &["foregroundColor"], motion(animated, 0.16, 0.0, LINEAR), || {
                    let text = if is_active { active } else if touched { BONE } else { BONE_DIM };
                    tab.label.setForegroundColor(Some(&color(text, 1.0)));
                });
                let dotted = i as i32 == dot;
                let size = if dotted { 6.0 } else { 2.4 };
                still(|| {
                    tab.dot.setPosition(CGPoint::new(tab.x + tab.width - 6.0, HEIGHT - 8.0));
                    tab.dot.setBackgroundColor(Some(&dot_color));
                });
                change(&tab.dot, &["bounds", "cornerRadius"], motion(animated, 0.28, 0.0, POP), || {
                    tab.dot.setBounds(rect(0.0, 0.0, size, size));
                    tab.dot.setCornerRadius(size / 2.0);
                });
                change(&tab.dot, &["opacity"], motion(animated, 0.18, 0.0, LINEAR), || {
                    tab.dot.setOpacity(if dotted { 1.0 } else { 0.0 });
                });
            }
        }
        // a dialog is waiting for an answer
        change(&self.root, &["opacity"], motion(animated, 0.2, 0.0, LINEAR), || {
            self.root.setOpacity(if nav.enabled { 1.0 } else { 0.35 });
        });
    }
}

/// Moves a box to `x`, all of the Touch Bar's height. Only the move is
/// animated; as in tabs.slint, a new width applies at once.
fn place(layer: &CALayer, x: CGFloat, width: CGFloat, motion: Motion) {
    change(layer, &["position"], motion, || layer.setFrame(rect(x, 0.0, width, HEIGHT)));
}

/// Springs a selector to `to`, an x and a width, squashing it against the
/// outer `edges` of the tabs. Core Animation can't squash by itself, so it gets
/// every frame of the way.
fn hop(selector: &CALayer, to: (CGFloat, CGFloat), edges: (CGFloat, CGFloat), seconds: f64) {
    let target = rect(to.0, PAD, to.1, HEIGHT - PAD * 2.0);
    let before = selector.frame();
    if before == target {
        // keeps the hop it's in
        return;
    }
    // SAFETY: only read from
    let from = unsafe { selector.presentationLayer() }.map_or(before, |on_screen| on_screen.frame());
    still(|| selector.setFrame(target));
    let keys = ["position.x", "bounds.size.width"].map(NSString::from_str);
    if seconds == 0.0 {
        keys.iter().for_each(|key| selector.removeAnimationForKey(key));
        return;
    }
    let frames = hop_frames((from.origin.x, from.size.width), to, edges);
    let middles = frames.iter().map(|(x, width)| x + width / 2.0).collect();
    let widths = frames.iter().map(|(_, width)| *width).collect();
    for (key, values) in keys.iter().zip::<[Vec<CGFloat>; 2]>([middles, widths]) {
        let values: Vec<Retained<AnyObject>> = values.into_iter().map(|v| NSNumber::new_f64(v).into()).collect();
        let animation = CAKeyframeAnimation::animationWithKeyPath(Some(key));
        // SAFETY: both properties are numbers
        unsafe { animation.setValues(Some(&NSArray::from_retained_slice(&values))) };
        animation.setDuration(seconds);
        selector.addAnimation_forKey(&animation, Some(key));
    }
}

/// The x and width of a selector at even steps of a hop: `Selector` in
/// tabs.slint, with the same least width.
fn hop_frames(from: (CGFloat, CGFloat), to: (CGFloat, CGFloat), edges: (CGFloat, CGFloat)) -> Vec<(CGFloat, CGFloat)> {
    const STEPS: u32 = 32;
    (0..=STEPS)
        .map(|step| {
            let t = ease(HOP, CGFloat::from(step) / CGFloat::from(STEPS));
            let at = from.0 + (to.0 - from.0) * t;
            let span = from.1 + (to.1 - from.1) * t;
            let least = span * 0.6;
            let x = at.min(edges.1 - least).max(edges.0);
            (x, ((at + span).min(edges.1) - x).max(least))
        })
        .collect()
}

/// How far along a `cubic-bezier` curve is once `time` of it (0 to 1) is over.
fn ease([a, b, c, d]: [f32; 4], time: CGFloat) -> CGFloat {
    let along = |p: f32, q: f32, t: CGFloat| {
        let (p, q, u) = (CGFloat::from(p), CGFloat::from(q), 1.0 - t);
        3.0 * u * u * t * p + 3.0 * u * t * t * q + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..30 {
        let middle = (low + high) / 2.0;
        if along(a, c, middle) < time { low = middle } else { high = middle }
    }
    along(b, d, high)
}

/// Runs `set` without Core Animation's own animations.
fn still(set: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    set();
    CATransaction::commit();
}

/// Runs `set` and animates those of `keys` it changed, from wherever they are
/// on screen. One that stays the same keeps the animation it's in.
fn change(layer: &CALayer, keys: &[&str], Motion(seconds, delay, curve): Motion, set: impl FnOnce()) {
    let keys: Vec<_> = keys.iter().map(|key| NSString::from_str(key)).collect();
    let read = |layer: &CALayer, key: &NSString| layer.valueForKeyPath(key);
    let before: Vec<_> = keys.iter().map(|key| read(layer, key)).collect();
    // SAFETY: only read from
    let on_screen = unsafe { layer.presentationLayer() };
    let from: Vec<_> = keys.iter().map(|key| read(on_screen.as_deref().unwrap_or(layer), key)).collect();
    still(set);
    for ((key, before), from) in keys.iter().zip(before).zip(from) {
        let now = read(layer, key);
        if same(before.as_deref(), now.as_deref()) {
            continue;
        }
        if seconds == 0.0 {
            layer.removeAnimationForKey(key);
            continue;
        }
        let animation = CABasicAnimation::animationWithKeyPath(Some(key));
        // SAFETY: both are values of the property being animated
        unsafe {
            animation.setFromValue(from.as_deref());
            animation.setToValue(now.as_deref());
            animation.setFillMode(kCAFillModeBackwards);
        }
        animation.setDuration(seconds);
        if delay > 0.0 {
            animation.setBeginTime(CACurrentMediaTime() + delay);
        }
        let [a, b, c, d] = curve;
        animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(a, b, c, d)));
        layer.addAnimation_forKey(&animation, Some(key));
    }
}

fn same(a: Option<&AnyObject>, b: Option<&AnyObject>) -> bool {
    match (a, b) {
        // SAFETY: every value here is an NSObject or bridged to one
        (Some(a), Some(b)) => unsafe { msg_send![a, isEqual: b] },
        (None, None) => true,
        _ => false,
    }
}

fn rect(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
}

fn color(rgb: u32, alpha: CGFloat) -> CFRetained<CGColor> {
    let part = |shift: u32| CGFloat::from((rgb >> shift) as u8) / 255.0;
    CGColor::new_srgb(part(16), part(8), part(0), alpha)
}

fn slint_color(c: slint::Color) -> CFRetained<CGColor> {
    color(u32::from_be_bytes([0, c.red(), c.green(), c.blue()]), 1.0)
}

fn strings(model: &ModelRc<SharedString>) -> Vec<SharedString> {
    model.iter().collect()
}

/// The font with this number in [`TouchBarNav`].
fn font(number: i32) -> Option<CFRetained<CTFont>> {
    let data = match number {
        0 => SERIF,
        2 => ATKINSON,
        3 => OPENDYSLEXIC,
        _ => return system_font(),
    };
    bundled_font(data).or_else(system_font)
}

/// Slint keeps its fonts to itself, so Core Text gets its own copy.
fn bundled_font(data: &'static [u8]) -> Option<CFRetained<CTFont>> {
    let data = CFData::from_static_bytes(data);
    // SAFETY: the function returns an array of font descriptors
    unsafe {
        let found = CTFontManagerCreateFontDescriptorsFromData(&data);
        let found: CFRetained<CFArray<CTFontDescriptor>> = CFRetained::cast_unchecked(found);
        found.get(0).map(|font| CTFont::with_font_descriptor(&font, FONT_SIZE, ptr::null()))
    }
}

fn system_font() -> Option<CFRetained<CTFont>> {
    // SAFETY: no language means the system's
    unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::System, FONT_SIZE, None) }
}

#[derive(Default)]
struct Ivars {
    bar: OnceCell<RefCell<Bar>>,
    nav: RefCell<TouchBarNav>,
    /// Something has been laid out, so changes from here on are animated.
    settled: Cell<bool>,
}

define_class!(
    // SAFETY: NSView may be subclassed, and nothing here implements Drop
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "LyraTouchBarNav"]
    #[ivars = Ivars]
    struct NavView;

    unsafe impl NSObjectProtocol for NavView {}

    impl NavView {
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: CGSize) {
            // SAFETY: NSView's own, with the same signature
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.resized(size.width);
        }

        #[unsafe(method(touchesBeganWithEvent:))]
        fn touches_began(&self, event: &NSEvent) {
            self.press(self.under(event, NSTouchPhase::Began));
        }

        #[unsafe(method(touchesMovedWithEvent:))]
        fn touches_moved(&self, event: &NSEvent) {
            // sliding off a tab lets go of it, as with the mouse
            let on = self.under(event, NSTouchPhase::Moved);
            if on.is_none() || on != self.pressed() {
                self.press(None);
            }
        }

        #[unsafe(method(touchesEndedWithEvent:))]
        fn touches_ended(&self, event: &NSEvent) {
            let pressed = self.pressed();
            let on = self.under(event, NSTouchPhase::Ended);
            self.press(None);
            if let Some((level, i)) = pressed.filter(|_| pressed == on) {
                with_app(|app| match level {
                    Level::Main => app.ui().invoke_touch_bar_tab(i as i32),
                    Level::Sub => app.ui().invoke_touch_bar_sub(i as i32),
                });
            }
        }

        #[unsafe(method(touchesCancelledWithEvent:))]
        fn touches_cancelled(&self, _event: &NSEvent) {
            self.press(None);
        }
    }
);

impl NavView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        // SAFETY: NSView's designated initialiser
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 0.0, HEIGHT)] };
        let root = CALayer::new();
        // the layer before `wantsLayer`: it's ours, AppKit leaves it alone
        this.setLayer(Some(&root));
        this.setWantsLayer(true);
        let _ = this.ivars().bar.set(RefCell::new(Bar::new(root)));
        this.setAllowedTouchTypes(NSTouchTypeMask::Direct);
        // With no width of its own it gets all the room between the esc key and
        // the Control Strip. Asking for more gets more, cut off at the end.
        this.setTranslatesAutoresizingMaskIntoConstraints(false);
        this
    }

    fn show(&self, nav: TouchBarNav) {
        self.ivars().nav.replace(nav);
        self.update(self.ivars().settled.get());
    }

    fn resized(&self, width: CGFloat) {
        // also called while NSView sets itself up
        let Some(bar) = self.ivars().bar.get() else { return };
        if bar.borrow().width == width {
            return;
        }
        bar.borrow_mut().width = width;
        self.update(false);
        self.ivars().settled.set(width > 0.0);
    }

    fn update(&self, animated: bool) {
        if let Some(bar) = self.ivars().bar.get() {
            bar.borrow_mut().show(&self.ivars().nav.borrow(), animated);
        }
    }

    fn pressed(&self) -> Option<(Level, usize)> {
        self.ivars().bar.get().and_then(|bar| bar.borrow().pressed)
    }

    fn press(&self, on: Option<(Level, usize)>) {
        let Some(bar) = self.ivars().bar.get() else { return };
        if bar.borrow().pressed != on {
            bar.borrow_mut().pressed = on;
            self.update(true);
        }
    }

    /// The tab under the finger that `event` is about.
    fn under(&self, event: &NSEvent, phase: NSTouchPhase) -> Option<(Level, usize)> {
        let nav = self.ivars().nav.borrow();
        if !nav.enabled {
            return None;
        }
        let touch = event.touchesMatchingPhase_inView(phase, Some(self)).anyObject()?;
        let x = touch.locationInView(Some(self)).x;
        let bar = self.ivars().bar.get()?.borrow();
        // the outgoing sub-tabs don't belong to this page
        let sub = bar.sub.hit(x).filter(|_| nav.subs.row_count() > 0).map(|i| (Level::Sub, i));
        sub.or_else(|| bar.main.hit(x).map(|i| (Level::Main, i)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_never_outgrow_their_room() {
        let texts = [47.0, 80.0, 72.0, 30.0, 52.0, 38.0];
        for room in [100.0, 350.0, 420.0, 900.0] {
            for even in [false, true] {
                let total: CGFloat = tab_widths(&texts, room, even).iter().sum();
                assert!(total <= room + 0.001, "{total} in {room}");
            }
        }
        assert!(tab_widths(&[], 100.0, true).is_empty());
    }

    #[test]
    fn even_tabs_share_a_width_when_they_fit() {
        assert_eq!(tab_widths(&[40.0, 50.0], 400.0, true), [74.0, 74.0]);
        assert_eq!(tab_widths(&[40.0, 50.0], 400.0, false), [66.0, 76.0]);
    }

    #[test]
    fn a_hop_to_either_end_squashes_inside_the_edges() {
        let edges = (2.0, 302.0);
        let (first, last) = ((2.0, 75.0), (227.0, 75.0));
        for (from, to) in [(first, last), (last, first)] {
            let frames = hop_frames(from, to, edges);
            let near = |a: (CGFloat, CGFloat), b: (CGFloat, CGFloat)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
            assert!(near(frames[0], from) && near(*frames.last().unwrap(), to), "{frames:?}");
            assert!(frames.iter().all(|(x, w)| *x >= 2.0 - 0.001 && x + w <= 302.001), "{frames:?}");
            let narrowest = frames.iter().map(|f| f.1).fold(CGFloat::MAX, CGFloat::min);
            assert!((60.0..72.0).contains(&narrowest), "{narrowest}");
        }
    }

    #[test]
    fn a_hop_to_a_middle_tab_overshoots_unsquashed() {
        let frames = hop_frames((2.0, 75.0), (152.0, 75.0), (2.0, 302.0));
        assert!(frames.iter().any(|(x, _)| *x > 154.0));
        assert!(frames.iter().all(|(_, w)| (w - 75.0).abs() < 0.01));
    }

    #[test]
    fn a_hop_animates_the_layer_only_when_it_moves() {
        let layer = CALayer::new();
        let keys = || layer.animationKeys().map_or(0, |keys| keys.len());
        hop(&layer, (2.0, 75.0), (2.0, 302.0), 0.0);
        assert_eq!(keys(), 0);
        hop(&layer, (227.0, 75.0), (2.0, 302.0), 0.32);
        assert_eq!(keys(), 2);
        assert_eq!(layer.frame(), rect(227.0, PAD, 75.0, HEIGHT - PAD * 2.0));
        hop(&layer, (2.0, 75.0), (2.0, 302.0), 0.0);
        assert_eq!(keys(), 0);
    }

    #[test]
    fn the_fonts_load() {
        for data in [SERIF, ATKINSON, OPENDYSLEXIC] {
            assert!(bundled_font(data).is_some());
        }
    }
}
