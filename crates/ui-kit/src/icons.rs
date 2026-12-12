//! Decorative header and navigation icons from lucide-static 1.87.0.
//! The ISC licence for Lucide and the MIT licence for icons derived from Feather are in
//! `crates/ui-kit/LICENSE-lucide`.
//! Each icon inherits the surrounding text colour. Its accompanying text or the accessible
//! name of its control identifies the action.

use leptos::prelude::*;

/// A symbol of the header or the navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// The mark of the brand: Lucide «fan», the fan of the heat pump.
    Brand,
    /// «Menü» while the navigation is closed: Lucide «menu».
    Menu,
    /// Add an item.
    Plus,
    /// Read the current values again: Lucide «rotate-cw».
    Refresh,
    /// «Menü» while the navigation is open: Lucide «x».
    Close,
    /// Download the chart table.
    Download,
    /// Show the chart data table: Lucide «table-2».
    Table,
    /// Edit a card: Lucide «pencil».
    Edit,
    /// Remove a card: Lucide «trash-2».
    Remove,
    /// The account: Lucide «circle-user-round».
    Account,
    /// Sign out: Lucide «log-out».
    Logout,
    /// Open a source on another site: Lucide «external-link».
    ExternalLink,
    /// Language selection: Lucide «languages».
    Languages,
    /// The arrow of a group of pages: Lucide «chevron-down».
    Chevron,
    /// «Übersicht»: Lucide «layout-dashboard».
    Overview,
    /// «Raumtemperatur»: Lucide «thermometer».
    Temperature,
    /// Hot water: Lucide «droplet».
    Water,
    /// A heating or cooling circuit: Lucide «route».
    Circuit,
    /// «Anlagenteile»: Lucide «layers».
    Parts,
    /// «Energiekosten»: Lucide «zap».
    Energy,
    /// «Änderungen»: Lucide «history».
    Changes,
    /// «Fehler»: Lucide «triangle-alert».
    Errors,
    /// «System»: Lucide «info».
    System,
    /// «Einstellungen»: Lucide «settings-2».
    Settings,
    /// Normal installation status: Lucide «circle-check».
    CircleCheck,
}

/// The drawing of a symbol, 24 units square, hidden from assistive technology.
pub fn icon(symbol: Icon) -> AnyView {
    let shape = match symbol {
        Icon::Brand => view! {
            <path d="M10.827 16.379a6.082 6.082 0 0 1-8.618-7.002l5.412 1.45a6.082 6.082 0 0 1 7.002-8.618l-1.45 5.412a6.082 6.082 0 0 1 8.618 7.002l-5.412-1.45a6.082 6.082 0 0 1-7.002 8.618z" />
            <path d="M12 12v.01" />
        }
        .into_any(),
        Icon::Menu => view! {
            <path d="M4 5h16" />
            <path d="M4 12h16" />
            <path d="M4 19h16" />
        }
        .into_any(),
        Icon::Plus => view! { <path d="M12 5v14M5 12h14" /> }.into_any(),
        Icon::Download => view! { <path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4" /> }.into_any(),
        Icon::Table => view! {
            <rect x="3" y="3" width="18" height="18" rx="2" />
            <path d="M3 9h18M3 15h18M12 3v18" />
        }.into_any(),
        Icon::Edit => view! {
            <path d="M21.17 6.81a1 1 0 0 0-3.99-3.99L3.84 16.17a2 2 0 0 0-.5.83l-1.32 4.35a.5.5 0 0 0 .62.62l4.35-1.32a2 2 0 0 0 .83-.5z" />
            <path d="m15 5 4 4" />
        }.into_any(),
        Icon::Remove => view! {
            <path d="M3 6h18M19 6v14a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6m3 0V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2M10 11v6m4-6v6" />
        }.into_any(),
        Icon::Refresh => view! {
            <path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8" />
            <path d="M21 3v5h-5" />
            <path d="M21 12a9 9 0 1 1-18 0" />
        }.into_any(),
        Icon::Close => view! {
            <path d="M18 6 6 18" />
            <path d="m6 6 12 12" />
        }
        .into_any(),
        Icon::Account => view! {
            <path d="M17.925 20.056a6 6 0 0 0-11.851.001" />
            <circle cx="12" cy="11" r="4" />
            <circle cx="12" cy="12" r="10" />
        }
        .into_any(),
        Icon::Logout => view! {
            <path d="M10 17l5-5-5-5" />
            <path d="M15 12H3" />
            <path d="M15 3h4a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-4" />
        }.into_any(),
        Icon::ExternalLink => view! {
            <path d="M15 3h6v6" />
            <path d="M21 3l-9 9" />
            <path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
        }.into_any(),
        Icon::Languages => view! {
            <path d="m5 8 6 6M4 14l6-6 2-3M2 5h12M7 2v3m15 17-5-10-5 10m2-4h6" />
        }.into_any(),
        Icon::Chevron => view! { <path d="m6 9 6 6 6-6" /> }.into_any(),
        Icon::Overview => view! {
            <rect width="7" height="9" x="3" y="3" rx="1" />
            <rect width="7" height="5" x="14" y="3" rx="1" />
            <rect width="7" height="9" x="14" y="12" rx="1" />
            <rect width="7" height="5" x="3" y="16" rx="1" />
        }
        .into_any(),
        Icon::Temperature => view! { <path d="M14 4v10.54a4 4 0 1 1-4 0V4a2 2 0 0 1 4 0" /> }.into_any(),
        Icon::Water => view! {
            <path d="M12 22a7 7 0 0 0 7-7c0-2-1-3.9-3-5.5S12.5 5.5 12 2c-.5 3.5-2 5.9-4 7.5S5 13 5 15a7 7 0 0 0 7 7z" />
        }.into_any(),
        Icon::Circuit => view! {
            <circle cx="6" cy="19" r="2" />
            <circle cx="18" cy="5" r="2" />
            <path d="M8 19h8.5a3.5 3.5 0 0 0 0-7h-9a3.5 3.5 0 0 1 0-7H16" />
        }.into_any(),
        Icon::Parts => view! {
            <path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z" />
            <path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12" />
            <path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17" />
        }
        .into_any(),
        Icon::Energy => view! {
            <path d="M15.914 4a1.5 1.5 0 0 0-2.474-1.561l-9 9A1.5 1.5 0 0 0 5.5 14h4.002a.5.5 0 0 1 .471.666L8.086 20a1.5 1.5 0 0 0 2.475 1.56l9-9A1.5 1.5 0 0 0 18.5 10h-3.997a.5.5 0 0 1-.472-.667z" />
        }
        .into_any(),
        Icon::Changes => view! {
            <path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
            <path d="M3 3v5h5" />
            <path d="M12 7v5l4 2" />
        }
        .into_any(),
        Icon::Errors => view! {
            <path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3" />
            <path d="M12 9v4" />
            <path d="M12 17h.01" />
        }
        .into_any(),
        Icon::System => view! {
            <circle cx="12" cy="12" r="10" />
            <path d="M12 16v-4" />
            <path d="M12 8h.01" />
        }
        .into_any(),
        Icon::Settings => view! {
            <path d="M14 17H5" />
            <path d="M19 7h-9" />
            <circle cx="17" cy="17" r="3" />
            <circle cx="7" cy="7" r="3" />
        }
        .into_any(),
        Icon::CircleCheck => view! {
            <circle cx="12" cy="12" r="10" />
            <path d="m9 12 2 2 4-4" />
        }.into_any(),
    };
    view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
            {shape}
        </svg>
    }
    .into_any()
}

/// The shared icon and visible text of a menu item.
pub fn menu_item_label(symbol: Icon, label: impl IntoView) -> impl IntoView {
    view! {
        <span class="menu-item-label">{icon(symbol)}<span>{label}</span></span>
    }
}
