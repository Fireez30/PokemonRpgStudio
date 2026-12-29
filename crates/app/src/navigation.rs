//! Navigation definitions and owned navigation state for the application shell.
//!
//! The definitions in this module are immutable descriptions of the available
//! destinations. All mutable state (the selected page, selected tabs, and open
//! overlays) lives in [`NavigationState`], which is owned by `StudioApp`.

use std::collections::HashMap;

/// Width below which the shell uses a top bar and an overlay menu.
pub const NARROW_WIDTH: f32 = 600.0;
/// Width below which the shell uses an icon rail instead of a full sidebar.
pub const MEDIUM_WIDTH: f32 = 900.0;
/// Width of the expanded desktop sidebar, in egui points.
pub const SIDEBAR_WIDTH: f32 = 220.0;
/// Width of the medium-layout icon rail, in egui points.
pub const RAIL_WIDTH: f32 = 64.0;
/// Height of the narrow-layout top bar, in egui points.
pub const TOP_BAR_HEIGHT: f32 = 52.0;

/// The three responsive arrangements supported by the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    /// Top bar with a menu drawn over the page.
    Compact,
    /// Icon rail with labels available in an overlay.
    Rail,
    /// Expanded, fixed-width sidebar.
    Sidebar,
}

impl LayoutMode {
    /// Choose a layout using the same breakpoints as the reference application.
    pub fn for_width(width: f32) -> Self {
        if width < NARROW_WIDTH {
            Self::Compact
        } else if width < MEDIUM_WIDTH {
            Self::Rail
        } else {
            Self::Sidebar
        }
    }

    /// Width reserved for persistent navigation in this mode.
    pub const fn persistent_navigation_width(self) -> f32 {
        match self {
            Self::Compact => 0.0,
            Self::Rail => RAIL_WIDTH,
            Self::Sidebar => SIDEBAR_WIDTH,
        }
    }

    /// Whether this mode has a navigation overlay that can be opened.
    pub const fn has_overlay(self) -> bool {
        !matches!(self, Self::Sidebar)
    }
}

/// Stable identifiers for top-level destinations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Sheets,
    SheetEditor,
    Trainers,
    Pokedex,
    Moves,
    Abilities,
    Teams,
    Encounters,
    Shops,
    ItemWiki,
    Tools,
    Settings,
}

impl PageId {
    /// All destinations in display order.
    pub const ALL: [Self; 12] = [
        Self::Sheets,
        Self::SheetEditor,
        Self::Trainers,
        Self::Pokedex,
        Self::Moves,
        Self::Abilities,
        Self::Teams,
        Self::Encounters,
        Self::Shops,
        Self::ItemWiki,
        Self::Tools,
        Self::Settings,
    ];

    /// Return the immutable display definition for this destination.
    pub fn definition(self) -> &'static PageDefinition {
        PAGE_DEFINITIONS
            .iter()
            .find(|definition| definition.id == self)
            .unwrap_or(&PAGE_DEFINITIONS[0])
    }

    /// Human-readable destination title.
    pub fn title(self) -> &'static str {
        self.definition().title
    }

    /// Short symbol used by the icon rail.
    pub fn icon(self) -> &'static str {
        self.definition().icon
    }

    /// Tabs belonging to this destination, if any.
    pub fn tabs(self) -> &'static [TabDefinition] {
        self.definition().tabs
    }
}

/// Stable identifiers for tabs within a destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabId {
    List,
    Database,
    Manager,
    Card,
    View,
    Edit,
    Dice,
    TypeChart,
    Analyzer,
    Whiteboard,
}

/// Immutable description of one tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabDefinition {
    pub id: TabId,
    pub title: &'static str,
}

/// Immutable description of one top-level destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageDefinition {
    pub id: PageId,
    pub title: &'static str,
    pub icon: &'static str,
    pub description: &'static str,
    pub tabs: &'static [TabDefinition],
}

const SHEET_TABS: &[TabDefinition] = &[
    TabDefinition {
        id: TabId::List,
        title: "List",
    },
    TabDefinition {
        id: TabId::Database,
        title: "Database",
    },
];
const TEAM_TABS: &[TabDefinition] = &[
    TabDefinition {
        id: TabId::Manager,
        title: "Manager",
    },
    TabDefinition {
        id: TabId::Card,
        title: "Card",
    },
];
const SHOP_TABS: &[TabDefinition] = &[
    TabDefinition {
        id: TabId::View,
        title: "View",
    },
    TabDefinition {
        id: TabId::Edit,
        title: "Edit",
    },
];
const TRAINER_TABS: &[TabDefinition] = &[
    TabDefinition {
        id: TabId::View,
        title: "View",
    },
    TabDefinition {
        id: TabId::Edit,
        title: "Edit",
    },
];
const TOOL_TABS: &[TabDefinition] = &[
    TabDefinition {
        id: TabId::Dice,
        title: "Dice",
    },
    TabDefinition {
        id: TabId::TypeChart,
        title: "Type Chart",
    },
    TabDefinition {
        id: TabId::Analyzer,
        title: "Analyzer",
    },
    TabDefinition {
        id: TabId::Whiteboard,
        title: "Whiteboard",
    },
];

/// Display definitions for every destination in the shell.
///
/// This is definition data, not navigation state; mutable selection is kept in
/// [`NavigationState`].
pub const PAGE_DEFINITIONS: &[PageDefinition] = &[
    PageDefinition {
        id: PageId::Sheets,
        title: "Sheets",
        icon: "▤",
        description: "Character sheets and the sheet database",
        tabs: SHEET_TABS,
    },
    PageDefinition {
        id: PageId::SheetEditor,
        title: "Sheet Editor",
        icon: "✎",
        description: "Edit the selected character sheet",
        tabs: &[],
    },
    PageDefinition {
        id: PageId::Trainers,
        title: "Trainers",
        icon: "♙",
        description: "Create, view, and edit trainer sheets",
        tabs: TRAINER_TABS,
    },
    PageDefinition {
        id: PageId::Pokedex,
        title: "Pokedex",
        icon: "◉",
        description: "Browse and edit Pokémon species",
        tabs: &[],
    },
    PageDefinition {
        id: PageId::Moves,
        title: "Moves",
        icon: "↗",
        description: "Browse the move database",
        tabs: &[],
    },
    PageDefinition {
        id: PageId::Abilities,
        title: "Abilities",
        icon: "✦",
        description: "Browse the ability database",
        tabs: &[],
    },
    PageDefinition {
        id: PageId::Teams,
        title: "Teams",
        icon: "♟",
        description: "Manage teams and view team cards",
        tabs: TEAM_TABS,
    },
    PageDefinition {
        id: PageId::Encounters,
        title: "Encounters",
        icon: "⚔",
        description: "Build and review encounters",
        tabs: &[],
    },
    PageDefinition {
        id: PageId::Shops,
        title: "Shops",
        icon: "▦",
        description: "View and edit shops",
        tabs: SHOP_TABS,
    },
    PageDefinition {
        id: PageId::ItemWiki,
        title: "Item Wiki",
        icon: "ℹ",
        description: "Browse the item wiki",
        tabs: &[],
    },
    PageDefinition {
        id: PageId::Tools,
        title: "Tools",
        icon: "⚙",
        description: "Dice, type chart, analyzer, and whiteboard",
        tabs: TOOL_TABS,
    },
    PageDefinition {
        id: PageId::Settings,
        title: "Settings",
        icon: "⚙",
        description: "Application preferences and data locations",
        tabs: &[],
    },
];

/// Mutable navigation state owned by the application, never by a global static.
#[derive(Clone, Debug)]
pub struct NavigationState {
    selected_page: PageId,
    selected_tabs: HashMap<PageId, TabId>,
    pub compact_menu_open: bool,
    pub rail_labels_open: bool,
}

impl Default for NavigationState {
    fn default() -> Self {
        Self {
            selected_page: PageId::Sheets,
            selected_tabs: HashMap::new(),
            compact_menu_open: false,
            rail_labels_open: false,
        }
    }
}

impl NavigationState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn selected_page(&self) -> PageId {
        self.selected_page
    }

    /// Get the selected tab, defaulting to the first tab for pages that have one.
    pub fn selected_tab(&self, page: PageId) -> Option<TabId> {
        let first = page.tabs().first()?.id;
        Some(self.selected_tabs.get(&page).copied().unwrap_or(first))
    }

    pub fn selected_tab_title(&self, page: PageId) -> Option<&'static str> {
        let selected = self.selected_tab(page)?;
        page.tabs()
            .iter()
            .find(|tab| tab.id == selected)
            .map(|tab| tab.title)
    }

    /// Select a destination and close any transient navigation overlay.
    pub fn select_page(&mut self, page: PageId) {
        self.selected_page = page;
        self.close_overlays();
    }

    /// Select a tab if it belongs to `page`; returns whether it was accepted.
    pub fn select_tab(&mut self, page: PageId, tab: TabId) -> bool {
        if !page.tabs().iter().any(|candidate| candidate.id == tab) {
            return false;
        }
        self.selected_tabs.insert(page, tab);
        true
    }

    pub fn set_compact_menu_open(&mut self, open: bool) {
        self.compact_menu_open = open;
        if open {
            self.rail_labels_open = false;
        }
    }

    pub fn toggle_compact_menu(&mut self) {
        let open = !self.compact_menu_open;
        self.set_compact_menu_open(open);
    }

    pub fn set_rail_labels_open(&mut self, open: bool) {
        self.rail_labels_open = open;
        if open {
            self.compact_menu_open = false;
        }
    }

    pub fn toggle_rail_labels(&mut self) {
        let open = !self.rail_labels_open;
        self.set_rail_labels_open(open);
    }

    pub fn close_overlays(&mut self) {
        self.compact_menu_open = false;
        self.rail_labels_open = false;
    }
}

/// Backwards-friendly descriptive alias for page consumers.
pub type NavigationPage = PageId;
/// Backwards-friendly descriptive alias for tab consumers.
pub type NavigationTab = TabId;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_a_title_and_unique_id() {
        assert_eq!(PageId::ALL.len(), PAGE_DEFINITIONS.len());
        for (index, page) in PageId::ALL.into_iter().enumerate() {
            assert_eq!(page.definition().id, page);
            assert!(!page.title().is_empty());
            assert!(!page.icon().is_empty());
            assert_eq!(PAGE_DEFINITIONS[index].id, page);
        }
    }

    #[test]
    fn tab_definitions_match_the_shell_contract() {
        let titles = |page: PageId| page.tabs().iter().map(|tab| tab.title).collect::<Vec<_>>();
        assert_eq!(titles(PageId::Sheets), ["List", "Database"]);
        assert_eq!(titles(PageId::Teams), ["Manager", "Card"]);
        assert_eq!(titles(PageId::Shops), ["View", "Edit"]);
        assert_eq!(titles(PageId::Trainers), ["View", "Edit"]);
        assert_eq!(
            titles(PageId::Tools),
            ["Dice", "Type Chart", "Analyzer", "Whiteboard"]
        );
        for page in [
            PageId::SheetEditor,
            PageId::Pokedex,
            PageId::Moves,
            PageId::Abilities,
            PageId::Encounters,
            PageId::ItemWiki,
            PageId::Settings,
        ] {
            assert!(page.tabs().is_empty(), "unexpected tabs for {page:?}");
        }
    }

    #[test]
    fn navigation_state_is_per_instance_and_validates_tabs() {
        let mut first = NavigationState::new();
        let second = NavigationState::new();
        assert_eq!(first.selected_page(), PageId::Sheets);
        assert_eq!(first.selected_tab(PageId::Sheets), Some(TabId::List));
        assert!(first.select_tab(PageId::Sheets, TabId::Database));
        assert!(!first.select_tab(PageId::Sheets, TabId::Card));
        assert_eq!(first.selected_tab(PageId::Sheets), Some(TabId::Database));
        assert_eq!(second.selected_tab(PageId::Sheets), Some(TabId::List));

        first.select_tab(PageId::Tools, TabId::Whiteboard);
        first.select_page(PageId::Tools);
        assert_eq!(first.selected_tab_title(PageId::Tools), Some("Whiteboard"));
        assert_eq!(second.selected_page(), PageId::Sheets);
    }

    #[test]
    fn responsive_thresholds_are_exact() {
        assert_eq!(LayoutMode::for_width(0.0), LayoutMode::Compact);
        assert_eq!(LayoutMode::for_width(599.0), LayoutMode::Compact);
        assert_eq!(LayoutMode::for_width(600.0), LayoutMode::Rail);
        assert_eq!(LayoutMode::for_width(899.0), LayoutMode::Rail);
        assert_eq!(LayoutMode::for_width(900.0), LayoutMode::Sidebar);
        assert_eq!(LayoutMode::for_width(1280.0), LayoutMode::Sidebar);
        assert_eq!(LayoutMode::Compact.persistent_navigation_width(), 0.0);
        assert_eq!(LayoutMode::Rail.persistent_navigation_width(), RAIL_WIDTH);
        assert_eq!(
            LayoutMode::Sidebar.persistent_navigation_width(),
            SIDEBAR_WIDTH
        );
    }
}
