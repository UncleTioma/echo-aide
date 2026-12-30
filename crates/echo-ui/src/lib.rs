//! echo-ui: immediate-mode `Ui` that paints and records in one pass.
//!
//! A view is `fn(&mut Ui<A>)`. One pass paints through a [`Canvas`] and records a [`Frame`]: hits (rect, action,
//! role, name, focus), focus order, motions and accessibility nodes. The record drives hit testing, keyboard focus,
//! hover feedback and UI Automation, so no widget tree can disagree with the picture. All coordinates are logical
//! px (the host divides device px by the scale). No Windows dependency.
//!
//! ```
//! use echo_ui::*;
//!
//! #[derive(Clone, Debug, PartialEq)]
//! enum Msg { Save, Mute }
//!
//! fn view(ui: &mut Ui<Msg>) {
//!     ui.inset(Insets::all(8.0), 8.0, |ui| {
//!         ui.label("Volume");
//!         ui.row(Size::Fixed(32.0), 8.0, |ui| {
//!             ui.icon_button('\u{E767}', "Mute", Msg::Mute);
//!             ui.button("Save", Msg::Save);
//!         });
//!     });
//! }
//!
//! let (theme, mut canvas) = (Theme::dark(), RecordingCanvas::new());
//! let mut session = Session::new();
//! let bounds = Rect::new(0.0, 0.0, 240.0, 120.0);
//! session.run(&mut canvas, &theme, 1.0, &Input::default(), bounds, view);
//! assert_eq!(session.frame().hits.len(), 2);
//! assert_eq!(session.frame().hits[1].name, "Save");
//! ```

pub mod a11y;
mod canvas;
mod controls;
mod dialog;
mod editor;
mod gallery;
mod geom;
mod ids;
mod indicators;
mod input;
mod interact;
mod layout;
mod list;
pub mod markdown;
mod menu;
mod popup;
mod record;
mod scroll;
mod select;
mod slider;
mod textfield;
mod theme;
mod tooltip;
mod topics;
mod ui;
mod vlist;

pub use a11y::{
    A11yDiff, A11yItem, A11yTree, PropertyChange, PropertyChangeKind, StructureChange, StructureChangeKind, ROOT_ID,
};

pub use canvas::{Canvas, DrawOp, ImageId, MathMetrics, RecordingCanvas, TextAlign, TextOpts, TextStyle};
pub use controls::ButtonKind;
pub use dialog::{Confirm, DialogResponse};
pub use editor::{ClickTracker, EditorOpts, EditorResponse, EditorState};
pub use gallery::{controls_gallery, GALLERY_SIZE};
pub use geom::{Color, Insets, Point, Rect};
pub use ids::{hash_with, WidgetId};
pub use indicators::Tone;
pub use input::{Button, Ime, Input, Key, KeyPress, Mods};
pub use interact::{Event, Interaction, DRAG_THRESHOLD};
pub use layout::{distribute, split, CrossAlign, Dir, Size};
pub use list::{list_key, ListResponse, ListState};
pub use markdown::{Markdown, MarkdownHit, TextPos};
pub use menu::{MenuItem, MenuOutcome, MenuState};
pub use popup::{place_popup, Side};
pub use record::{A11yNode, Cursor, Frame, Hit, MotionDecl, MotionKind, PopupKind, PopupRequest, Role};
pub use scroll::{ScrollModel, DECAY, MAX_OVERSCROLL, WHEEL_STEP};
pub use select::{filter, SelectKey, SelectResponse, SelectState};
pub use slider::{SliderResponse, SliderSpec};
pub use textfield::FieldResponse;
pub use theme::{contrast, ControlStyle, HighContrast, Look, Shadow, Theme, ThemeKind, FONT_FAMILY, ICON_FAMILY};
pub use tooltip::{Tooltip, TOOLTIP_DELAY_MS, TOOLTIP_MAX_MS};
pub use topics::{needs_repaint, Scheduler, Topics};
pub use ui::{Env, Response, Session, Spec, Ui};
pub use vlist::VirtualList;
