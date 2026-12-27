//! Reusable egui widgets and small, owned overlay services.

use egui::{
    Align2, Color32, Context, CornerRadius, Frame, Id, InnerResponse, Margin, Order, Response,
    RichText, TextEdit, Ui, Window,
};

use crate::theme::{
    BADGE_CORNER_RADIUS, CARD_CORNER_RADIUS, Palette, SPACING_MD, SPACING_SM, class_color,
    context_palette, text_on, type_color,
};

/// Draw a colored, rounded label with a contrast-aware foreground.
pub fn colored_badge(ui: &mut Ui, text: &str, background: Color32) -> Response {
    let text = text.trim();
    if text.is_empty() {
        return ui.label("");
    }
    Frame::NONE
        .fill(background)
        .corner_radius(CornerRadius::same(BADGE_CORNER_RADIUS))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .size(12.0)
                    .strong()
                    .color(text_on(background)),
            );
        })
        .response
}

/// Draw a badge for any RPG type name. Unknown names remain visible in gray.
pub fn type_badge(ui: &mut Ui, type_name: impl AsRef<str>) -> Response {
    let type_name = type_name.as_ref();
    colored_badge(ui, type_name, type_color(type_name))
}

/// Draw a badge for a known [`RpgType`](crate::theme::RpgType).
pub fn rpg_type_badge(ui: &mut Ui, rpg_type: crate::theme::RpgType) -> Response {
    colored_badge(ui, rpg_type.as_str(), rpg_type.color())
}

/// Draw a Physical/Special/Status (or custom) class badge.
pub fn class_badge(ui: &mut Ui, class_name: impl AsRef<str>) -> Response {
    let class_name = class_name.as_ref();
    colored_badge(ui, class_name, class_color(class_name))
}

/// Draw a wrapping row of type badges.
pub fn type_badges<I, T>(ui: &mut Ui, types: I) -> InnerResponse<()>
where
    I: IntoIterator<Item = T>,
    T: AsRef<str>,
{
    ui.horizontal_wrapped(|ui| {
        for type_name in types {
            type_badge(ui, type_name);
        }
    })
}

/// A consistent page title, optional subtitle, and separator.
pub fn page_heading(ui: &mut Ui, title: &str, subtitle: Option<&str>) -> InnerResponse<()> {
    ui.vertical(|ui| {
        ui.label(RichText::new(title).heading().strong());
        if let Some(subtitle) = subtitle.filter(|subtitle| !subtitle.trim().is_empty()) {
            ui.label(RichText::new(subtitle).weak());
        }
        ui.add_space(SPACING_SM);
        ui.separator();
        ui.add_space(SPACING_SM);
    })
}

/// A titled content card with the active theme's surface and border colors.
pub fn card<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let colors = context_palette(ui.ctx());
    Frame::NONE
        .fill(colors.surface)
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(CARD_CORNER_RADIUS))
        .inner_margin(Margin::same(16))
        .show(ui, add_contents)
}

/// A card with a strong section heading above its contents.
pub fn section<R>(
    ui: &mut Ui,
    title: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    card(ui, |ui| {
        ui.label(RichText::new(title).size(17.0).strong());
        ui.add_space(SPACING_SM);
        add_contents(ui)
    })
}

/// A labeled single-line text field which expands to the available width.
///
/// The returned response is the text edit response, so callers can react to
/// `changed()`, `lost_focus()`, or accessibility events directly.
pub fn labeled_text_field(ui: &mut Ui, label: &str, value: &mut String, hint: &str) -> Response {
    ui.vertical(|ui| {
        let label_response = ui.label(label);
        let width = ui.available_width().max(80.0);
        ui.add(
            TextEdit::singleline(value)
                .hint_text(hint.to_owned())
                .desired_width(width),
        )
        .labelled_by(label_response.id)
    })
    .inner
}

/// The severity and color of a transient notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    Info,
    Success,
    Warning,
    Error,
}

impl NotificationKind {
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Info => "ℹ",
            Self::Success => "✓",
            Self::Warning => "⚠",
            Self::Error => "!",
        }
    }

    pub fn color(self, colors: &Palette) -> Color32 {
        match self {
            Self::Info => colors.info,
            Self::Success => colors.success,
            Self::Warning => colors.warning,
            Self::Error => colors.error,
        }
    }
}

/// One notification owned by a [`NotificationCenter`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub id: u64,
    pub kind: NotificationKind,
    pub message: String,
}

/// Maximum number of retained notifications. When the list is full the oldest
/// entry is dropped so a persistent failure reported every frame cannot grow
/// the backing store without bound.
pub const MAX_NOTIFICATIONS: usize = 64;

/// Per-app notification state; no global singleton is used.
#[derive(Clone, Debug)]
pub struct NotificationCenter {
    next_id: u64,
    notifications: Vec<Notification>,
}

impl Default for NotificationCenter {
    fn default() -> Self {
        Self {
            next_id: 1,
            notifications: Vec::new(),
        }
    }
}

impl NotificationCenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a notification and return its stable, app-local ID.
    ///
    /// An identical notification that is still active is deduplicated: the
    /// existing ID is returned and no duplicate is stored, so a persistent
    /// save failure reported every frame does not stack up copies. Once the
    /// list exceeds [`MAX_NOTIFICATIONS`] the oldest entries are dropped.
    pub fn push(&mut self, kind: NotificationKind, message: impl Into<String>) -> u64 {
        let message = message.into();
        if let Some(existing) = self
            .notifications
            .iter()
            .find(|notification| notification.kind == kind && notification.message == message)
        {
            return existing.id;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.notifications.push(Notification { id, kind, message });
        while self.notifications.len() > MAX_NOTIFICATIONS {
            self.notifications.remove(0);
        }
        id
    }

    pub fn info(&mut self, message: impl Into<String>) -> u64 {
        self.push(NotificationKind::Info, message)
    }

    pub fn success(&mut self, message: impl Into<String>) -> u64 {
        self.push(NotificationKind::Success, message)
    }

    pub fn warning(&mut self, message: impl Into<String>) -> u64 {
        self.push(NotificationKind::Warning, message)
    }

    pub fn error(&mut self, message: impl Into<String>) -> u64 {
        self.push(NotificationKind::Error, message)
    }

    pub fn dismiss(&mut self, id: u64) {
        self.notifications
            .retain(|notification| notification.id != id);
    }

    pub fn clear(&mut self) {
        self.notifications.clear();
    }

    pub fn len(&self) -> usize {
        self.notifications.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notifications.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Notification> {
        self.notifications.iter()
    }
}

/// Show up to four recent notifications in a foreground overlay.
///
/// Notifications remain until dismissed or cleared; feature pages can choose
/// when to remove them based on their own workflow.
pub fn notification_overlay(ctx: &Context, center: &mut NotificationCenter) {
    if center.is_empty() {
        return;
    }
    let colors = context_palette(ctx);
    // Clone the small display list so the close buttons can mutate the center
    // after the Area closure has finished without aliasing it.
    let notifications = center.iter().rev().take(4).cloned().collect::<Vec<_>>();
    let mut dismiss = None;
    let _ = egui::Area::new(Id::unique("studio_notification_overlay"))
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
        .show(ctx, |ui| {
            ui.set_max_width(380.0);
            for notification in notifications {
                let accent = notification.kind.color(&colors);
                Frame::NONE
                    .fill(colors.surface)
                    .stroke(egui::Stroke::new(1.0, accent))
                    .corner_radius(CornerRadius::same(CARD_CORNER_RADIUS))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(notification.kind.icon())
                                    .color(accent)
                                    .strong(),
                            );
                            ui.label(notification.message.as_str());
                            if ui.small_button("×").clicked() {
                                dismiss = Some(notification.id);
                            }
                        });
                    });
                ui.add_space(SPACING_SM);
            }
        });
    if let Some(id) = dismiss {
        center.dismiss(id);
    }
}

/// Alias emphasizing that notifications are drawn as an overlay.
pub fn show_notifications(ctx: &Context, center: &mut NotificationCenter) {
    notification_overlay(ctx, center);
}

/// Content and presentation options for a confirmation window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationDialog {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub cancel_label: String,
    pub destructive: bool,
}

impl ConfirmationDialog {
    pub fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: "Confirm".to_owned(),
            cancel_label: "Cancel".to_owned(),
            destructive: false,
        }
    }

    pub fn with_confirm_label(mut self, label: impl Into<String>) -> Self {
        self.confirm_label = label.into();
        self
    }

    pub fn with_cancel_label(mut self, label: impl Into<String>) -> Self {
        self.cancel_label = label.into();
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }
}

/// The result of rendering a confirmation overlay for one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationResult {
    Pending,
    Confirmed,
    Cancelled,
}

/// Render a confirmation window and clear its state after a decision.
///
/// The caller owns the `Option`, making it straightforward to keep a pending
/// confirmation in `StudioApp` or in a feature page's local state.
pub fn confirmation_overlay(
    ctx: &Context,
    dialog: &mut Option<ConfirmationDialog>,
) -> ConfirmationResult {
    let Some(current) = dialog.clone() else {
        return ConfirmationResult::Pending;
    };
    let colors = context_palette(ctx);
    let mut open = true;
    let mut result = ConfirmationResult::Pending;
    let _ = Window::new(current.title.clone())
        .id(Id::unique("studio_confirmation_overlay"))
        .open(&mut open)
        .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .movable(false)
        .default_size([420.0, 160.0])
        .show(ctx, |ui| {
            ui.label(current.message.as_str());
            ui.add_space(SPACING_MD);
            ui.horizontal(|ui| {
                if ui.button(current.cancel_label.as_str()).clicked() {
                    result = ConfirmationResult::Cancelled;
                }
                let mut confirm = egui::Button::new(current.confirm_label.as_str());
                if current.destructive {
                    confirm = confirm.fill(colors.error);
                }
                if ui.add(confirm).clicked() {
                    result = ConfirmationResult::Confirmed;
                }
            });
        });

    if !open && result == ConfirmationResult::Pending {
        result = ConfirmationResult::Cancelled;
    }
    if result != ConfirmationResult::Pending {
        *dialog = None;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_ids_and_dismissal_are_owned_by_the_center() {
        let mut first = NotificationCenter::new();
        let second = NotificationCenter::new();
        let id = first.info("hello");
        first.error("bad");
        assert_eq!(first.len(), 2);
        assert_eq!(second.len(), 0);
        first.dismiss(id);
        assert_eq!(first.len(), 1);
        first.clear();
        assert!(first.is_empty());
    }

    #[test]
    fn confirmation_defaults_are_explicit() {
        let dialog = ConfirmationDialog::new("Delete", "Delete this item?")
            .with_confirm_label("Delete")
            .destructive(true);
        assert_eq!(dialog.cancel_label, "Cancel");
        assert_eq!(dialog.confirm_label, "Delete");
        assert!(dialog.destructive);
    }

    #[test]
    fn identical_active_notifications_are_deduplicated() {
        let mut center = NotificationCenter::new();
        let first = center.error("Could not save sheet");
        // Repeated identical failures (one per frame) reuse the active entry.
        for _ in 0..10 {
            let again = center.error("Could not save sheet");
            assert_eq!(again, first);
        }
        assert_eq!(center.len(), 1);
        // A different message or kind is still stored independently.
        center.error("Could not save team");
        center.warning("Could not save sheet");
        assert_eq!(center.len(), 3);
        // Once dismissed, the same message may be reported again.
        center.dismiss(first);
        let revived = center.error("Could not save sheet");
        assert_ne!(revived, first);
        assert_eq!(center.len(), 3);
    }

    #[test]
    fn notifications_are_capped_and_drop_the_oldest() {
        let mut center = NotificationCenter::new();
        for index in 0..(MAX_NOTIFICATIONS * 2) {
            center.info(format!("unique message {index}"));
        }
        assert_eq!(center.len(), MAX_NOTIFICATIONS);
        let messages = center
            .iter()
            .map(|notification| notification.message.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            messages.first().copied(),
            Some(format!("unique message {}", MAX_NOTIFICATIONS).as_str())
        );
        assert_eq!(
            messages.last().copied(),
            Some(format!("unique message {}", MAX_NOTIFICATIONS * 2 - 1).as_str())
        );
    }
}
