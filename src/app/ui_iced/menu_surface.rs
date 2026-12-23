//! Shared card chrome and solved geometry for framework-driven menus.
//!
//! Both menu surfaces this application renders on the `hoarfrost` menu engine —
//! the top-bar hamburger ([the hamburger surface](crate::ui_iced::hamburger)) and the
//! file-tree / tab [context menu](crate::ui_iced::context_menu) — mount the
//! same §4.8.1 card around a column of
//! `hoarfrost::surface::menu::view::MenuRow` widgets, and both solve
//! the same "one viewport rectangle per open card, root first" walk that the
//! `hoarfrost::surface::zorder::SurfaceRegistry` is fed.
//!
//! Exactly **two** things differ between the two surfaces, and both are
//! parameters here rather than copies:
//!
//! * where the **root** card is anchored — a synthesised navbar band for the
//!   hamburger (`UIF-FMENU-001`), the pointer for a context menu
//!   (`UIF-CMENU-001`);
//! * which message the click-away blocker publishes on dismissal.
//!
//! Keeping the shared half in one module is what stops the two surfaces from
//! drifting apart on card inset, card width, the row grid and the focus-id
//! wiring — the four things that are invisible in a diff once duplicated.
//!
//! # Geometry is solved once, then painted
//!
//! Nothing in the render path calls the anchor solver.
//! [`open_card_rects`](crate::ui_iced::menu_surface::open_card_rects) runs
//! from the reducer (via
//! [`AppState::refresh_hamburger_rects`](crate::ui_iced::app::AppState::refresh_hamburger_rects)
//! and its context-menu counterpart), and
//! [`overlay`](crate::ui_iced::menu_surface::overlay) paints exactly the
//! rectangles it is handed. A card past the end of `rects` is not mounted, so
//! an unsolved card can never appear at a guessed position.
//!
//! Unit tests live in the sibling `menu_surface_tests.rs` sidecar.

#[cfg(test)]
#[path = "menu_surface_tests.rs"]
mod tests;

/// Shared log-capture harness for the menu observability tests in
/// `menu_surface_tests`, `update_tests` and `app_tests`.
///
/// The file carries the `_tests` suffix so
/// `hoarfrost::token_lint::is_test_file` treats it
/// as fixture rather than shipped code: it is compiled only under `cfg(test)`
/// and defines no visual tokens, so counting it as a production file would
/// inflate the gate's scope without anything to check.
#[cfg(test)]
#[path = "menu_log_capture_tests.rs"]
pub(crate) mod log_capture;

use std::collections::HashMap;

use iced::widget::{Column, container, stack};
use iced::{Element, Length, Padding, Point, Rectangle, Size};

use hoarfrost::geometry::anchor::{self, Placement};
use hoarfrost::surface::menu::cascade::{IgnoredReason, MenuCascade, OpenCard};
use hoarfrost::surface::menu::model::{Menu, MenuId};
use hoarfrost::surface::menu::view::{self, MenuRow, RowEvent};
use hoarfrost::token::space;

use crate::error_codes::menu as menu_codes;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{MenuMessage, Message};
use crate::ui_iced::overlay;

/// Why [`open_card_rects`] dropped an open card instead of solving a rectangle
/// for it, and the [NFR-004] code that names it in the log.
///
/// Every variant means the same thing to the user — a card that is open in the
/// cascade but never appears on screen — so each is an `ERROR`. What differs is
/// *which* link in the anchor chain broke, which is the whole value of
/// separating them: without the reason the only way to tell is a debugger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardDropReason {
    /// The card's parent never received a rectangle, so the trigger row inside
    /// it cannot be derived.
    ParentRectMissing,
    /// The trigger names a parent card the cascade does not hold.
    ParentMenuMissing,
    /// The trigger row index is past the end of the parent menu.
    RowRectMissing,
}

impl CardDropReason {
    /// The [NFR-004] error code for this drop reason.
    #[must_use]
    pub const fn error_code(self) -> &'static str {
        match self {
            Self::ParentRectMissing => menu_codes::CARD_PARENT_RECT_MISSING,
            Self::ParentMenuMissing => menu_codes::CARD_PARENT_MENU_MISSING,
            Self::RowRectMissing => menu_codes::CARD_ROW_RECT_MISSING,
        }
    }

    /// The broken link, phrased for the log line.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::ParentRectMissing => "parent card was never solved to a rectangle",
            Self::ParentMenuMissing => "cascade does not hold the trigger's parent card",
            Self::RowRectMissing => "trigger row index is past the end of the parent menu",
        }
    }
}

/// A [NFR-009]-safe rendering of a [`MenuId`] for a log field.
///
/// Context-menu ids are **built from the user's filesystem path**:
/// [`context_menu::root_id`](crate::ui_iced::context_menu::root_id) emits
/// `context.dir.<path>`, `context.file.<path>`, `context.multi.<paths>` and
/// `context.tab.<index>.<path>`, and every submenu under one inherits that
/// prefix. Printing such an id verbatim would ship the user's directory
/// structure out of the application boundary, which [NFR-009] forbids.
///
/// Only the *kind* segment survives: `context.dir.<redacted>` still says
/// which builder produced the card and which menu family it belongs to, which
/// is all the log needs to identify the route. Hamburger ids are static
/// (`hamburger`, `hamburger.<section>`) and pass through untouched, because
/// there the id is the diagnostic and carries nothing personal.
///
/// Redaction is keyed on the prefix rather than on a per-call-site decision so
/// a new path-bearing id cannot leak by forgetting to redact at a new site.
#[must_use]
pub(crate) fn safe_menu_id(id: &MenuId) -> String {
    use crate::ui_iced::context_menu::CONTEXT_MENU_ID_PREFIX;

    let raw = id.as_str();
    let Some(rest) = raw.strip_prefix(&format!("{CONTEXT_MENU_ID_PREFIX}.")) else {
        return raw.to_string();
    };
    let kind = rest.split('.').next().unwrap_or("");
    format!("{CONTEXT_MENU_ID_PREFIX}.{kind}.<redacted>")
}

/// The [`IgnoredReason`] discriminant as a stable, groupable log token.
///
/// The reason is never rendered with `?`: every variant carries a
/// [`MenuId`], and a context-menu id embeds the user's path
/// ([`safe_menu_id`]). A label is also better for alerting than a debug dump
/// whose shape changes with the payload.
#[must_use]
pub(crate) fn refusal_label(reason: Option<&IgnoredReason>) -> &'static str {
    match reason {
        None => "none",
        Some(IgnoredReason::NotOpen) => "not_open",
        Some(IgnoredReason::AlreadyOpen { .. }) => "already_open",
        Some(IgnoredReason::UnknownCard { .. }) => "unknown_card",
        Some(IgnoredReason::NotSubmenu { .. }) => "not_submenu",
        Some(IgnoredReason::NoFocusableRows { .. }) => "no_focusable_rows",
        Some(IgnoredReason::RowOutOfRange { .. }) => "row_out_of_range",
        Some(IgnoredReason::NothingFocused { .. }) => "nothing_focused",
    }
}

/// The row index a refusal addressed, when its variant carries one.
#[must_use]
pub(crate) fn refusal_row(reason: Option<&IgnoredReason>) -> Option<usize> {
    match reason {
        Some(IgnoredReason::NotSubmenu { row, .. })
        | Some(IgnoredReason::RowOutOfRange { row, .. }) => Some(*row),
        _ => None,
    }
}

/// Reports an open card that cannot be painted ([NFR-001], [NFR-004]).
///
/// This is the loud half of [`open_card_rects`]'s `continue`: the card stays
/// open in the cascade, so nothing else in the app will ever mention it again,
/// and a menu that silently fails to appear is otherwise undiagnosable.
///
/// [NFR-009]: ids go through [`safe_menu_id`]; the rest are row indices and
/// viewport geometry — no paths, no user content.
fn log_card_dropped(
    card: &MenuId,
    parent: &MenuId,
    row: usize,
    reason: CardDropReason,
    viewport: Size,
    open_cards: usize,
) {
    tracing::error!(
        error_code = reason.error_code(),
        menu = %safe_menu_id(card),
        trigger = "menu.open_card_rects",
        parent = %safe_menu_id(parent),
        row,
        detail = reason.detail(),
        open_cards,
        viewport_w = viewport.width,
        viewport_h = viewport.height,
        "Menu card is open in the cascade but was dropped from the solved rect list and will never paint"
    );
}

/// Card inset between the card edge and its rows (`space.xs`, §4.8.1).
pub const CARD_INSET: f32 = space::XS;

/// Menu card width in logical pixels.
///
/// §4.8.1 gives a menu card a **range** (`224px..320px`) rather than a
/// value, and `hoarfrost` publishes no menu-card width token — the only
/// card-width constant in the framework is the Input Dialog's 320. So this is
/// the application's own choice, pinned at the low end of the spec range and
/// shared by every menu card the app draws. It is deliberately **not** a
/// restatement of a framework number, because no framework number exists.
pub const CARD_WIDTH: f32 = 224.0;

/// The card size §4.8.1 produces for `menu`: fixed width, height summed from
/// the framework's own per-kind row heights plus the card inset.
///
/// There is **no inter-row spacing**. The framework's row grid is contiguous,
/// with a separator row carrying its own 9 px.
///
/// Purity: pure function of `menu`.
#[must_use]
pub fn card_size(menu: &Menu) -> Size {
    let rows: f32 = menu.rows().iter().map(view::row_height).sum();
    Size::new(CARD_WIDTH, rows + CARD_INSET * 2.0)
}

/// The rectangle one row occupies inside an already-placed card.
///
/// Offset from the card's top-left by the inset plus the heights of every row
/// above it — the same contiguous grid [`card_size`] sums, which is what makes
/// a submenu land against the row rather than against the card.
///
/// Purity: pure function of `(menu, card, row)`.
#[must_use]
pub fn row_rect(menu: &Menu, card: Rectangle, row: usize) -> Option<Rectangle> {
    let target = menu.row(row)?;
    let offset: f32 = menu.rows()[..row].iter().map(view::row_height).sum();
    Some(Rectangle::new(
        Point::new(card.x + CARD_INSET, card.y + CARD_INSET + offset),
        Size::new(card.width - CARD_INSET * 2.0, view::row_height(target)),
    ))
}

/// Positions one card at its solved rectangle inside the full-window stack.
///
/// The overlay host mounts floating surfaces by padding a full-size container
/// out to the card's origin, which keeps the card in root-space coordinates
/// regardless of pane or scroll offsets.
pub fn positioned<'a>(card: Element<'a, Message>, rect: Rectangle) -> Element<'a, Message> {
    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: rect.y,
            right: 0.0,
            bottom: 0.0,
            left: rect.x,
        })
        .into()
}

/// Builds one open card: the §4.8.1 chrome around a column of [`MenuRow`]
/// widgets, mounted at the card's solved `rect`.
///
/// A submenu parent row is told whether its child is open so it paints the
/// Active-Submenu-Parent cell rather than a plain Hovered one. The rows
/// publish [`MenuMessage::RowPicked`] carrying the card path and row index;
/// the reducer runs
/// [`MenuCascade::activate_row`] and lets the
/// row's own `hoarfrost::surface::menu::model::ClosePolicy`
/// decide whether the menu survives the click.
///
/// The row's two hover reports are mapped alongside them onto
/// [`MenuMessage::RowEntered`] / [`MenuMessage::RowLeft`], which is the
/// only route the submenu aiming corridor (`UIF-PRIN-008`) has into the
/// reducer. Note what that mapping does **not** do: neither report can
/// reach the click-away `dismiss` message, so no pointer movement closes
/// a card from here. Dismissal stays the blocker's job alone.
pub fn card_element<'a>(
    card: &OpenCard,
    cascade: &MenuCascade,
    rect: Rectangle,
) -> Element<'a, Message> {
    let menu = card.menu();
    let mut rows = Column::<Message>::new();

    for (index, row) in menu.rows().iter().enumerate() {
        let child_open = row
            .child_id()
            .is_some_and(|child| cascade.is_card_open(child));
        let card = menu.id().clone();
        let address = MenuMessage::RowPicked {
            card: card.clone(),
            row: index,
        };

        rows = rows.push(
            MenuRow::new(
                row.clone(),
                menu.row_focus_id(row),
                move |event| match event {
                    RowEvent::Activated => Message::Menu(address.clone()),
                    RowEvent::Absorbed => Message::Menu(MenuMessage::InteractionIgnored),
                    RowEvent::Hovered => Message::Menu(MenuMessage::RowEntered {
                        card: card.clone(),
                        row: index,
                    }),
                    RowEvent::Unhovered => {
                        Message::Menu(MenuMessage::RowLeft { card: card.clone() })
                    }
                },
            )
            .palette(Palette::pro())
            .submenu_open(child_open),
        );
    }

    positioned(
        container(rows)
            .width(Length::Fixed(CARD_WIDTH))
            .padding(CARD_INSET)
            .style(overlay::card_style)
            .into(),
        rect,
    )
}

/// Builds the floating layers for every open card of `cascade` plus the
/// click-away blocker that dismisses the whole tree, without wrapping the base
/// element in an extra [`stack()`].
///
/// Returning sibling layers lets callers such as `view::overlay_host` keep the
/// base window permanently at index `0` of one root [`stack()`] so opening or
/// closing a menu never changes the base child's widget tag or wipes its cached
/// `Tree`.
///
/// `rects` is the output of [`open_card_rects`] for the same cascade and
/// viewport, index-aligned with [`MenuCascade::open_cards`]. `dismiss` is the
/// message the blocker publishes when the user clicks outside every card.
#[must_use]
pub fn overlay_layers<'a>(
    cascade: &MenuCascade,
    rects: &[Rectangle],
    dismiss: Message,
) -> Vec<Element<'a, Message>> {
    if !cascade.is_open() {
        return Vec::new();
    }

    let mut layers: Vec<Element<'a, Message>> = Vec::with_capacity(1 + rects.len());
    layers.push(overlay::input_blocker(dismiss).into());
    layers.extend(
        cascade
            .open_cards()
            .iter()
            .zip(rects)
            .map(|(card, rect)| card_element(card, cascade, *rect)),
    );
    layers
}

/// Renders every open card of `cascade` above `base`, plus the click-away
/// blocker that dismisses the whole tree.
///
/// `rects` is the output of [`open_card_rects`] for the same cascade and
/// viewport, index-aligned with [`MenuCascade::open_cards`]. `dismiss` is the
/// message the blocker publishes when the user clicks outside every card.
pub fn overlay<'a>(
    base: Element<'a, Message>,
    cascade: &MenuCascade,
    rects: &[Rectangle],
    dismiss: Message,
) -> Element<'a, Message> {
    let layers = overlay_layers(cascade, rects, dismiss);
    if layers.is_empty() {
        return base;
    }

    let mut all = Vec::with_capacity(1 + layers.len());
    all.push(base);
    all.extend(layers);

    stack(all).width(Length::Fill).height(Length::Fill).into()
}

/// Solves the viewport rectangle of every open card, root first.
///
/// A child card is anchored to the **row** that opened it, not to its parent
/// card (§4.8.1 / `UIF-FMENU-002`), so the parent's already-solved rectangle
/// is used to derive the trigger row's rectangle inside it. Cards whose parent
/// did not get a rectangle — which cannot happen for a cascade walked in open
/// order — are skipped rather than guessed at.
///
/// `root_placement` supplies the root card's placement, which is the one piece
/// of anchoring the two menu surfaces do differently.
///
/// These are the rectangles registered with the
/// `hoarfrost::surface::zorder::SurfaceRegistry`, which is
/// what makes a registered menu surface the card the user actually sees rather
/// than an empty region.
///
/// Purity: pure function of `(cascade, viewport, root_placement)`.
#[must_use]
pub fn open_card_rects(
    cascade: &MenuCascade,
    viewport: Size,
    root_placement: impl Fn(&Menu) -> Placement,
) -> Vec<Rectangle> {
    let view = Rectangle::new(Point::ORIGIN, viewport);
    let mut placed: HashMap<MenuId, Rectangle> = HashMap::new();
    let mut rects = Vec::new();
    let open_cards = cascade.open_cards();

    for card in open_cards {
        let rect = match card.trigger() {
            None => root_placement(card.menu()).rect(),
            Some(trigger) => {
                let Some(parent_rect) = placed.get(&trigger.parent).copied() else {
                    log_card_dropped(
                        card.id(),
                        &trigger.parent,
                        trigger.row,
                        CardDropReason::ParentRectMissing,
                        viewport,
                        open_cards.len(),
                    );
                    continue;
                };
                let Some(parent_menu) = cascade.card_menu(&trigger.parent) else {
                    log_card_dropped(
                        card.id(),
                        &trigger.parent,
                        trigger.row,
                        CardDropReason::ParentMenuMissing,
                        viewport,
                        open_cards.len(),
                    );
                    continue;
                };
                let Some(row_rect) = row_rect(parent_menu, parent_rect, trigger.row) else {
                    log_card_dropped(
                        card.id(),
                        &trigger.parent,
                        trigger.row,
                        CardDropReason::RowRectMissing,
                        viewport,
                        open_cards.len(),
                    );
                    continue;
                };
                anchor::solve(
                    anchor::Anchor::Control {
                        rect: row_rect,
                        alignment: anchor::ControlAlignment::submenu(),
                    },
                    card_size(card.menu()),
                    view,
                )
                .rect()
            }
        };

        placed.insert(card.id().clone(), rect);
        rects.push(rect);
    }

    report_rect_alignment(open_cards, &rects);
    rects
}

/// Reports the rect/open-card alignment invariant that
/// [`overlay`](crate::ui_iced::menu_surface::overlay) depends on, and returns
/// whether the two lists are aligned.
///
/// `overlay` zips `rects` with `open_cards()` index-for-index. A shortfall
/// therefore does not merely drop the last card — it shifts every later card
/// onto **another card's rectangle**, so the visible menu lands in the wrong
/// places rather than simply missing one entry. Each drop in the walk above
/// already named itself; this catches any other way the two lists can come
/// apart before the paint path trusts them.
///
/// Extracted from [`open_card_rects`] so the invariant can be forced directly
/// in a test — the walk itself only produces a shortfall through the drops,
/// which need a cascade the framework will not build.
fn report_rect_alignment(open_cards: &[OpenCard], rects: &[Rectangle]) -> bool {
    if rects.len() == open_cards.len() {
        return true;
    }
    tracing::error!(
        error_code = menu_codes::RECT_COUNT_MISMATCH,
        menu = %open_cards
            .first()
            .map(|card| safe_menu_id(card.id()))
            .unwrap_or_else(|| "<no open card>".to_string()),
        trigger = "menu.open_card_rects",
        open_cards = open_cards.len(),
        rects = rects.len(),
        painted = rects.len().min(open_cards.len()),
        "Solved rect list disagrees with the cascade's open-card list; zipped index-for-index, cards past the shortfall never paint and those before it paint at the wrong rectangle"
    );
    false
}
