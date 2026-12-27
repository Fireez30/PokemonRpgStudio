//! Clipboard helpers backed by egui's output commands.

use egui::Context;

/// Copy text through the current egui context.
///
/// egui delivers the copy command to the native backend during the frame. This
/// keeps clipboard handling identical on the supported desktop backends and
/// avoids a second platform-specific clipboard implementation.
pub fn copy_text(ctx: &Context, text: impl Into<String>) {
    ctx.copy_text(text.into());
}

/// Stateless service form for pages that prefer injected services.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClipboardService;

impl ClipboardService {
    pub fn copy_text(&self, ctx: &Context, text: impl Into<String>) {
        ctx.copy_text(text.into());
    }

    pub fn copy(&self, ctx: &Context, text: impl Into<String>) {
        self.copy_text(ctx, text);
    }
}
