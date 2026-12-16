//! A dashboard of readings and charts in the user's chosen order.

use crate::chart_editor::{ChartEdit, ChartEditor, automatic_title};
use crate::icons::{Icon, icon, menu_item_label};
use crate::board_move::{BoardDrag, ChartGrip};
use crate::charts::BoardChartActions;
use crate::text::{abbreviated, t, tf};
use crate::view::{CardDisplay, Layout, Size, layout, update_layout};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

#[derive(Clone, Copy)]
pub struct CardMenu {
    pub anchor: NodeRef<leptos::html::Button>,
    pub open: RwSignal<bool>,
    pub toggle: Callback<()>,
    pub label_key: &'static str,
}

#[derive(Clone, Copy, Default)]
pub enum CardTitleLevel {
    Section,
    #[default]
    Subsection,
}

/// The common title of a card, at the heading level of its place in the page.
#[component]
pub fn CardTitle(#[prop(optional)] level: CardTitleLevel, #[prop(optional)] id: Option<&'static str>, children: Children) -> impl IntoView {
    let title = children();
    match level {
        CardTitleLevel::Section => view! { <h2 class="card-title" id=id>{title}</h2> }.into_any(),
        CardTitleLevel::Subsection => view! { <h3 class="card-title" id=id>{title}</h3> }.into_any(),
    }
}

/// The dashboard heading, with its add action, history controls and optional source label.
#[component]
pub fn BoardHeading(
    title: Signal<String>,
    adding: RwSignal<bool>,
    #[prop(optional)] add_disabled: Option<Signal<bool>>,
    #[prop(default = NodeRef::new())] anchor: NodeRef<leptos::html::Div>,
    period: ViewFn,
    #[prop(optional)] source: Option<ViewFn>,
) -> impl IntoView {
    view! {
        <div class="page-head" node_ref=anchor>
            <h1>{move || title.get()}</h1>
            <div class="board-tools">
                <button type="button" class="chart-add" data-board-action="add"
                    disabled=move || add_disabled.is_some_and(|disabled| disabled.get())
                    aria-label=move || t("ui.board.add_tile") title=move || t("ui.board.add_tile")
                    on:click=move |_| adding.set(true)>{icon(Icon::Plus)}</button>
            </div>
            {period.run()}
            {source.map(|source| source.run())}
        </div>
    }
}

/// Dashboard cards and standalone charts share the same heading and title element.
#[component]
pub(crate) fn CardHeading(
    #[prop(into)] title: Signal<String>,
    #[prop(optional)] symbol: Signal<Option<Icon>>,
    #[prop(optional)] rename: Option<Callback<String>>,
    #[prop(optional)] menu: Option<CardMenu>,
    #[prop(optional)] grip: Option<(String, Callback<(String, String, bool)>)>,
) -> impl IntoView {
    let name = match rename {
        Some(save) => view! { <EditableTitle value=title save=save
            on_edit=Callback::new(move |()| { if let Some(menu) = menu { menu.open.set(false); } }) /> }.into_any(),
        None => (move || crate::text::abbreviated(&title.get())).into_any(),
    };
    view! {
        <header class="card-heading">
            {move || symbol.get().map(|symbol| view! { <span class="metric-symbol" aria-hidden="true">{icon(symbol)}</span> })}
            <CardTitle>{name}</CardTitle>
            {menu.map(|action| view! {
                <button type="button" class="chart-menu-button" data-chart-menu="" node_ref=action.anchor
                    aria-label=move || format!("{} · {}", t(action.label_key), title.get()) title=move || t(action.label_key)
                    aria-expanded=move || action.open.get().to_string() on:click=move |_| action.toggle.run(())>{icon(Icon::Menu)}</button>
            })}
            {grip.map(|(key, on_move)| view! { <ChartGrip key=key
                label=Signal::derive(move || tf("ui.board.move_chart", &[("name", title.get())])) on_move=on_move /> })}
        </header>
    }
}

/// A row of the board: its key and its heading.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: &'static str,
    pub title: String,
}

/// A card the board can show: its stable key, its row, its name and the line below the name in
/// the list of cards to add, its size where the user chose none, and its content.
#[derive(Clone)]
pub struct Card {
    pub key: String,
    pub row: &'static str,
    pub name: String,
    pub detail: String,
    pub series: Vec<String>,
    pub x_series: Option<String>,
    pub size: Size,
    pub view: ViewFn,
    pub symbol: Option<Icon>,
}

/// A recorded series an own chart can show: its key, its name, the part it belongs to and its unit.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesOption {
    pub key: String,
    pub name: String,
    pub part: String,
    /// User-facing source number for distinguishing identical names. Otherwise use the source key.
    pub part_number: Option<u32>,
    pub unit: String,
    /// Latest device reading, formatted with its unit or translated state.
    pub current_value: Option<String>,
    pub numeric: bool,
    /// The selected period can supply a minimum and a maximum for this source.
    pub extrema: bool,
    pub search_aliases: String,
    pub no_reading: bool,
    /// The device has confirmed this reading absent or inactive for the requested display.
    pub inactive: bool,
}

/// The row of the own charts; an application names it among its rows to give it a heading.
pub const CUSTOM_ROW: &str = "custom";

/// Keep a new chart visible while the application prepares its readings.
fn available(mut cards: Vec<Card>, custom: &std::collections::BTreeMap<String, Vec<String>>) -> Vec<Card> {
    for (key, series) in custom {
        if cards.iter().any(|card| card.key == *key) { continue; }
        cards.push(Card {
            key: key.clone(), row: CUSTOM_ROW, name: t("ui.board.custom"), detail: String::new(),
            series: series.clone(), x_series: None, size: Size::Medium, symbol: None,
            view: ViewFn::from(|| view! { <p class="context">{t("ui.board.custom_pending")}</p> }.into_any()),
        });
    }
    cards
}

/// Resolve the saved order, including dashboard layouts stored by row.
fn arrange(rows: &[Row], cards: &[Card], defaults: &[String], layout: &Layout) -> Vec<Card> {
    let find = |key: &str| cards.iter().find(|c| c.key == key);
    let mut shown: Vec<&Card> = defaults.iter().filter(|k| !layout.hidden.contains(k)).filter_map(|k| find(k)).collect();
    for key in &layout.added {
        if let Some(card) = find(key).filter(|c| !shown.iter().any(|s| s.key == c.key) && !layout.hidden.contains(&c.key)) {
            shown.push(card);
        }
    }
    let keys: Vec<_> = shown.iter().map(|card| card.key.clone()).collect();
    let legacy = rows.iter().map(|row| (row.id, shown.iter().filter(|c| c.row == row.id).map(|c| c.key.clone()).collect())).collect::<Vec<_>>();
    layout.dashboard_card_order(&keys, &legacy).into_iter().filter_map(|key| find(&key).cloned()).collect()
}

fn forget_chart(layout: &mut Layout, key: &str) {
    layout.added.retain(|item| item != key);
    if layout.custom.remove(key).is_some() {
        for order in layout.order.values_mut() { order.retain(|item| item != key); }
        layout.order.retain(|_, order| !order.is_empty());
    } else if !layout.hidden.iter().any(|item| item == key) {
        layout.hidden.push(key.into());
    }
    layout.titles.remove(key);
    layout.chart_groups.remove(key);
    layout.chart_series.remove(key);
    layout.chart_x.remove(key);
    layout.series_off.remove(key);
    layout.series_on.remove(key);
    layout.size.remove(key);
    layout.display.remove(key);
    layout.daily_extrema.remove(key);
    layout.feature_value.remove(key);
    layout.feature_labels.remove(key);
    layout.card_sums.remove(key);
    layout.references.retain(|item| item != key);
    layout.single.retain(|item| item != key);
}

fn focus_chart(key: String, selector: &'static str) {
    request_animation_frame(move || {
        let slots = document().query_selector_all(".board .slot[data-card]").ok();
        if let Some(slots) = slots {
            for i in 0..slots.length() {
                let Some(slot) = slots.get(i).and_then(|node| node.dyn_into::<web_sys::Element>().ok()) else { continue };
                if slot.get_attribute("data-card").as_deref() == Some(&key)
                    && let Ok(Some(control)) = slot.query_selector(selector)
                    && let Ok(control) = control.dyn_into::<web_sys::HtmlElement>() {
                    let _ = control.focus();
                    break;
                }
            }
        }
    });
}

fn focus_add() {
    request_animation_frame(|| {
        if let Ok(Some(el)) = document().query_selector(".overview [data-board-action=add]")
            && let Ok(button) = el.dyn_into::<web_sys::HtmlElement>() { let _ = button.focus(); }
    });
}

#[component]
fn CardName(value: String, #[prop(optional_no_strip)] label: Option<(String, String)>, save: Callback<String>, close: Callback<bool>) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    input.on_load(|field| {
        let _ = field.focus();
        field.select();
    });
    let timer = StoredValue::new_local(None::<TimeoutHandle>);
    let clear = move || {
        if let Some(Some(handle)) = timer.try_get_value() { handle.clear(); }
        let _ = timer.try_set_value(None);
    };
    on_cleanup(clear);
    let is_label = label.is_some();
    let initial = value.clone();
    let committed = RwSignal::new(false);
    let finish = Callback::new(move |focus: bool| {
        if committed.try_get_untracked().unwrap_or(true) { return; }
        if is_label && focus { crate::chart_focus::before_update(); }
        committed.set(true);
        clear();
        if let Some(field) = input.get_untracked() {
            let name = field.value().trim().to_owned();
            if !is_label || name != initial { save.run(name); }
        }
        close.run(focus);
    });
    let (label_key, placeholder) = label.unzip();
    let caption = placeholder.clone();
    view! {
        <span class=if is_label { "label-rename" } else { "chart-rename" } data-label-caption=caption>
            <input type="text" data-chart-title-input=(!is_label).then_some("") data-label-input=label_key
                node_ref=input prop:value=value maxlength="200" placeholder=placeholder
                aria-label=t(if is_label { "ui.editor.label" } else { "ui.editor.title" })
                on:input=move |ev| {
                    if is_label { return; }
                    clear();
                    let name = event_target_value(&ev).trim().to_owned();
                    if !name.is_empty() {
                        timer.set_value(set_timeout_with_handle(move || save.run(name), std::time::Duration::from_millis(900)).ok());
                    }
                }
                on:blur=move |_| finish.run(false)
                on:keydown=move |event| match event.key().as_str() {
                    "Escape" => {
                        event.prevent_default();
                        if is_label {
                            event.stop_propagation();
                            crate::chart_focus::before_update();
                        }
                        committed.set(true);
                        clear();
                        close.run(true);
                    }
                    "Enter" => { event.prevent_default(); finish.run(true); }
                    "Tab" if is_label => {
                        // Keep native tab navigation and finish even if it does not dispatch blur.
                        request_animation_frame(move || finish.run(false));
                    }
                    _ => {}
                } />
        </span>
    }
}

#[component]
pub fn EditableTitle(value: Signal<String>, save: Callback<String>, #[prop(optional)] on_edit: Option<Callback<()>>) -> impl IntoView {
    editable_name(value, None, None, save, on_edit)
}

/// Saves a label for its stable source key. An empty value restores the source name.
#[derive(Clone, Copy)]
pub struct LabelEdits(pub Callback<(String, String)>);

/// Provides the saved alias without any display qualifiers, such as a device name.
#[derive(Clone, Copy)]
pub struct LabelDrafts(pub Callback<String, Option<String>>);

/// Opens a single inline field for a name shared by every view of the same source.
#[component]
pub fn EditableLabel(value: Signal<String>, label_key: String, #[prop(optional)] on_edit: Option<Callback<()>>) -> impl IntoView {
    let Some(edits) = use_context::<LabelEdits>() else { return (move || value.with(|name| abbreviated(name))).into_any(); };
    let save_key = label_key.clone();
    let save = Callback::new(move |name| edits.0.run((save_key.clone(), name)));
    editable_name(value, Some(label_key), use_context::<LabelDrafts>(), save, on_edit)
}

fn editable_name(value: Signal<String>, label_key: Option<String>, drafts: Option<LabelDrafts>, save: Callback<String>, on_edit: Option<Callback<()>>) -> AnyView {
    let editing = RwSignal::new(false);
    let button = NodeRef::<leptos::html::Button>::new();
    let inline = NodeRef::<leptos::html::Span>::new();
    let finish = Callback::new(move |restore_focus: bool| {
        editing.set(false);
        if restore_focus {
            request_animation_frame(move || {
                if let Some(control) = button.try_get_untracked().flatten().filter(|control| control.is_connected()) {
                    let _ = control.focus();
                } else if let Some(control) = inline.try_get_untracked().flatten().filter(|control| control.is_connected()) {
                    let _ = control.focus();
                }
            });
        }
    });
    let is_label = label_key.is_some();
    let key = StoredValue::new(label_key);
    let start = move || {
        if let Some(action) = on_edit { action.run(()); }
        editing.set(true);
    };
    view! {
        <Show when=move || editing.get() fallback=move || {
            if is_label {
                view! {
                    <span role="button" tabindex="0" class="editable-label" data-edit-label=key.get_value() node_ref=inline
                        title=move || tf("ui.editor.rename_label", &[("name", value.get())])
                        on:click=move |_| start()
                        on:keydown=move |event| {
                            if matches!(event.key().as_str(), "Enter" | " ") {
                                event.prevent_default();
                                start();
                            }
                        }>
                        {move || value.with(|name| abbreviated(name))}
                    </span>
                }.into_any()
            } else {
                view! {
                    <button type="button" class="card-name" data-board-action="rename" node_ref=button
                        title=move || value.get() on:click=move |_| start()>
                        {move || value.get()}
                    </button>
                }.into_any()
            }
        }>
            {move || {
                let current = value.get_untracked();
                let label = key.get_value().map(|key| (key, current.clone()));
                let initial = match (&label, drafts) {
                    (Some((key, _)), Some(drafts)) => untrack(|| drafts.0.run(key.clone())).unwrap_or_default(),
                    _ => current,
                };
                view! { <CardName value=initial label=label save=save close=finish /> }
            }}
        </Show>
    }.into_any()
}

#[component]
fn DashboardCard(
    card_key: String,
    card: Signal<Option<Card>>,
    choices: Signal<Vec<SeriesOption>>,
    on_move: Callback<(String, String, bool)>,
    on_configure: Callback<String>,
    on_remove: Callback<String>,
) -> impl IntoView {
    let title_format = use_context::<Callback<String, String>>();
    let key = StoredValue::new(card_key.clone());
    let plot = Memo::new(move |_| layout().card_display(&key.get_value()).is_chart());
    let anchor = NodeRef::<leptos::html::Button>::new();
    let menu_open = RwSignal::new(false);
    let menu = BoardChartActions { anchor, open: menu_open, options: NodeRef::new(), table: NodeRef::new(), show_table: RwSignal::new(false) };
    provide_context(menu);
    let title = Memo::new(move |_| {
        let prefs = layout();
        let key = key.get_value();
        let title = prefs.titles.get(&key).cloned().unwrap_or_else(|| card.with(|card| {
            let preset = card.as_ref().filter(|_| !prefs.custom.contains_key(&key))
                .map(|card| (card.name.as_str(), card.series.as_slice()));
            let selected = prefs.chart_series.get(&key).or_else(|| prefs.custom.get(&key)).map(Vec::as_slice)
                .or_else(|| preset.map(|(_, series)| series)).unwrap_or_default();
            choices.with(|options| automatic_title(selected, options, preset))
        }));
        if let Some(format) = title_format { format.run(title) } else { title }
    });
    let save_title = Callback::new(move |value: String| {
        let key = key.get_value();
        if value.is_empty() {
            if untrack(layout).titles.contains_key(&key) {
                update_layout(move |layout| { layout.titles.remove(&key); });
            }
        } else if value != title.get_untracked() {
            update_layout(move |layout| { layout.titles.insert(key, value); });
        }
    });
    let label = move || format!("{} · {}", t("ui.card.menu"), title.get());
    let heading_menu = CardMenu {
        anchor, open: menu_open, label_key: "ui.card.menu",
        toggle: Callback::new(move |()| {
            let open = !menu_open.get_untracked();
            menu_open.set(open);
            if open { menu.set_table(false); }
        }),
    };
    let close_menu = Callback::new(move |()| menu_open.set(false));
    view! {
        <article class="slot dashboard-card" data-card=card_key.clone() data-card-id=card_key.clone()
            data-plot=move || plot.get().then_some("") data-size=move || if plot.get() { "m" } else { "s" }>
            <CardHeading title=title rename=save_title symbol=Signal::derive(move || card.with(|c| c.as_ref().and_then(|c| c.symbol)))
                menu=heading_menu grip=(key.get_value(), on_move) />
            <div class="card-body">{move || card.with(|c| c.as_ref().map(|c| c.view.clone())).map(|v| untrack(|| v.run()))}</div>
            <div class="chart-options" data-print-table=move || (menu_open.get() && menu.show_table.get()).then_some("true")>
                <crate::popover::Popover anchor=anchor open=menu_open.into()
                    on_dismiss=close_menu label=Signal::derive(label)
                    closable=Signal::derive(|| true) top_layer=true omit_close=menu.show_table>
                    <div class="chart-config" hidden=move || menu.show_table.get()>
                        <div node_ref=menu.options></div>
                        <button type="button" class="menu-item" data-chart-table="" on:click=move |_| menu.set_table(true)>
                            {menu_item_label(Icon::Table, move || t("ui.chart.table"))}
                        </button>
                        <button type="button" class="menu-item" data-board-action="configure" on:click=move |_| {
                            menu_open.set(false); on_configure.run(key.get_value());
                        }>{menu_item_label(Icon::Edit, move || t("ui.card.configure"))}</button>
                        <button type="button" class="menu-item" data-board-action="remove" on:click=move |_| {
                            menu_open.set(false); on_remove.run(key.get_value());
                        }>{menu_item_label(Icon::Remove, move || t("ui.card.remove"))}</button>
                    </div>
                    <div class="table" role="group" data-chart-table-content="" tabindex="-1" aria-label=t("ui.chart.table") hidden=move || !menu.show_table.get()>
                        {crate::charts::chart_table_tools(close_menu)}
                        <div node_ref=menu.table></div>
                    </div>
                </crate::popover::Popover>
            </div>
        </article>
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct BoardRows {
    readings: usize,
    charts: usize,
    occupied: usize,
    illustration: bool,
}

impl BoardRows {
    fn for_columns(columns: usize, readings: usize, charts: usize) -> Self {
        let occupied = readings % columns;
        if occupied == 0 { return Self::default(); }
        let spaces = columns - occupied;
        let shared = (spaces / 2).min(charts);
        Self {
            readings: readings.div_ceil(columns),
            charts: if shared > 0 { 1 + (charts - shared).div_ceil(columns / 2) } else { 0 },
            occupied,
            illustration: spaces - shared * 2 == 1,
        }
    }
}

#[component]
pub fn Board(
    rows: Signal<Vec<Row>>,
    cards: Signal<Vec<Card>>,
    /// The keys of the default of the current level, in their order.
    defaults: Signal<Vec<String>>,
    adding: RwSignal<bool>,
    /// The series an own chart may show; empty where the application offers none.
    #[prop(optional, into)]
    series: Signal<Vec<SeriesOption>>,
    #[prop(optional, into)] value_series: Signal<Vec<SeriesOption>>,
    #[prop(optional)] title_format: Option<Callback<String, String>>,
    #[prop(optional)] on_preview: Option<Callback<Vec<String>>>,
    #[prop(optional)] distribution: Option<Callback<String, bool>>,
    #[prop(optional)] distribution_available: Option<Callback<String, bool>>,
) -> impl IntoView {
    if let Some(format) = title_format { provide_context(format); }
    let dragging = RwSignal::new(false);
    provide_context(BoardDrag(dragging));
    let custom = Memo::new(move |_| layout().custom);
    let cards = Memo::new_owning(move |_| (custom.with(|custom| available(cards.get(), custom)), true));
    let edit_chart = RwSignal::new(None::<(Option<String>, ChartEdit)>);
    Effect::new(move |_| {
        if adding.get() {
            adding.set(false);
            edit_chart.set(Some((None, ChartEdit { daily_extrema: true, ..ChartEdit::default() })));
        }
    });
    // the parts of the layout that arrange the board: a switch of a series or a counted visit
    // leaves the board as it stands
    let current = Memo::new(move |_| {
        let l = layout();
        Layout { series_off: Default::default(), series_on: Default::default(), single: Vec::new(), references: Vec::new(), visits: 0, chosen: false, ..l }
    });
    let read_layout = move || untrack(layout);
    let apply = move |mut next: Layout, focus: Option<(String, &'static str)>| {
        next.known = defaults.get_untracked();
        update_layout(|l| *l = next);
        if let Some((key, selector)) = focus { focus_chart(key, selector); }
    };
    let on_configure = Callback::new(move |key: String| {
        let next = read_layout();
        let Some(card) = cards.get_untracked().into_iter().find(|c| c.key == key) else { return };
        let title = next.titles.get(&key).cloned().map(|title| match title_format {
            Some(format) => format.run(title),
            None => title,
        });
        let selected = next.chart_series.get(&key).or_else(|| next.custom.get(&key)).cloned().unwrap_or(card.series);
        let display = next.card_display(&key);
        let daily_extrema = next.card_daily_extrema(&key);
        let feature_value = next.feature_value.get(&key).copied();
        let feature_label = next.card_feature_label(&key);
        let x = next.chart_x(&key, card.x_series.as_deref());
        let sum = next.card_sums.get(&key).copied();
        edit_chart.set(Some((Some(key), ChartEdit { title, series: selected, display, daily_extrema, feature_value, feature_label, sum, x })));
    });
    let save_series = Callback::new(move |values: ChartEdit| {
        let Some((key, _)) = edit_chart.get_untracked() else { return };
        let mut next = read_layout();
        let creating = key.is_none();
        let key = if let Some(key) = key {
            let native = cards.with_untracked(|cards| cards.iter().find(|c| c.key == key).map(|c| c.series.clone())).unwrap_or_default();
            let saved = next.chart_series.get(&key).or_else(|| next.custom.get(&key)).unwrap_or(&native);
            if saved != &values.series {
                next.series_off.remove(&key);
                next.series_on.remove(&key);
                if let Some(custom) = next.custom.get_mut(&key) {
                    *custom = values.series;
                    next.chart_series.remove(&key);
                } else if values.series == native {
                    next.chart_series.remove(&key);
                } else {
                    next.chart_series.insert(key.clone(), values.series);
                }
            }
            key
        } else {
            let key = (1..).map(|n| format!("custom:{n}")).find(|k| !next.custom.contains_key(k)).unwrap();
            next.custom.insert(key.clone(), values.series);
            next.added.push(key.clone());
            key
        };
        let native_x = cards.with_untracked(|cards| cards.iter().find(|card| card.key == key).and_then(|card| card.x_series.clone()));
        next.set_chart_x(&key, native_x.as_deref(), values.x);
        next.set_card_display(&key, values.display);
        next.set_card_daily_extrema(&key, values.daily_extrema);
        next.set_card_feature(&key, values.feature_value);
        next.set_card_feature_label(&key, values.feature_label);
        next.set_card_sum(&key, values.sum);
        if let Some(title) = values.title {
            next.titles.insert(key.clone(), title);
        } else {
            next.titles.remove(&key);
        }
        if creating { edit_chart.set(None); }
        apply(next, creating.then_some((key, "[data-board-action=rename]")));
    });
    let index = Memo::new_owning(move |previous| {
        let mut by_key: std::collections::BTreeMap<_, _> = cards.get().into_iter().map(|card| (card.key.clone(), card)).collect();
        // Keep a held card mounted when its last available series disappears.
        if dragging.get() && let Some(previous) = previous {
            for (key, card) in previous { by_key.entry(key).or_insert(card); }
        }
        (by_key, true)
    });
    let missing = move |options: Signal<Vec<SeriesOption>>| Memo::new(move |_| options.with(|rows| rows.iter()
        .filter(|row| row.no_reading || row.inactive).map(|row| row.key.clone()).collect::<std::collections::BTreeSet<_>>()));
    let missing_plots = missing(series);
    let missing_values = missing(value_series);
    let show_card = move |card: &Card, prefs: &Layout| {
        let display = prefs.card_display(&card.key);
        if display == CardDisplay::Distribution {
            return distribution_available.is_none_or(|available| available.run(card.key.clone()));
        }
        let selected = prefs.chart_series.get(&card.key).or_else(|| prefs.custom.get(&card.key)).unwrap_or(&card.series);
        let history = display == CardDisplay::History;
        if prefs.custom.contains_key(&card.key) {
            let choices = if history { series } else { value_series };
            return choices.with(|rows| rows.iter().any(|row| !row.no_reading && !row.inactive && selected.contains(&row.key)));
        }
        let missing = if history { missing_plots } else { missing_values };
        selected.is_empty() || missing.with(|keys| selected.iter().any(|key| !keys.contains(key)))
    };
    let groups = Memo::new_owning(move |previous: Option<[Vec<String>; 2]>| {
        // New readings can redraw a card immediately. Keep its slot stable through the drop.
        if dragging.get() && let Some(groups) = previous { return (groups, false); }
        let prefs = current.get();
        let (values, history): (Vec<_>, Vec<_>) = arrange(&rows.get(), &cards.get(), &defaults.get(), &prefs)
            .into_iter().filter(|card| show_card(card, &prefs)).map(|card| card.key)
            .partition(|key| prefs.card_display(key) == CardDisplay::Values);
        let groups = [values, history];
        let changed = previous.as_ref() != Some(&groups);
        (groups, changed)
    });
    let board_cards = NodeRef::<leptos::html::Div>::new();
    let columns = RwSignal::new(1usize);
    let resize = StoredValue::new_local(None::<(web_sys::ResizeObserver, Closure<dyn FnMut()>)>);
    Effect::new(move |_| {
        let Some(element) = board_cards.get() else { return };
        let measure = move || {
            let Some(element) = board_cards.try_get_untracked().flatten() else { return };
            let count = window().get_computed_style(&element).ok().flatten()
                .and_then(|style| style.get_property_value("--reading-columns").ok())
                .and_then(|text| text.trim().parse::<usize>().ok()).filter(|count| *count > 0).unwrap_or(1);
            if columns.try_get_untracked() != Some(count) { let _ = columns.try_set(count); }
        };
        measure();
        let callback = Closure::<dyn FnMut()>::new(measure);
        if let Ok(observer) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()) {
            observer.observe(&element);
            resize.update_value(|watch| {
                if let Some((previous, _)) = watch.replace((observer, callback)) { previous.disconnect(); }
            });
        }
    });
    on_cleanup(move || {
        resize.try_update_value(|watch| {
            if let Some((observer, _)) = watch.take() { observer.disconnect(); }
        });
    });
    let packed = Memo::new(move |_| groups.with(|[readings, charts]| BoardRows::for_columns(columns.get(), readings.len(), charts.len())));
    let move_chart = Callback::new(move |(from, to, after): (String, String, bool)| {
        if from == to { return; }
        let mut next = read_layout();
        let mut order: Vec<_> = groups.with_untracked(|groups| groups.iter().flatten().cloned().collect());
        if !order.contains(&from) { return; }
        order.retain(|key| key != &from);
        let Some(index) = order.iter().position(|key| key == &to) else { return };
        order.insert(index + usize::from(after), from.clone());
        next.set_dashboard_card_order(order);
        apply(next, Some((from, "[data-chart-grip]")));
    });
    let on_remove = Callback::new(move |key: String| {
        let neighbor = groups.with_untracked(|groups| {
            let shown: Vec<_> = groups.iter().flatten().collect();
            let index = shown.iter().position(|item| *item == &key)?;
            shown.get(index + 1).or_else(|| shown[..index].last()).copied().cloned()
        });
        let mut next = read_layout();
        forget_chart(&mut next, &key);
        apply(next, None);
        if let Some(key) = neighbor { focus_chart(key, "[data-chart-menu]"); } else { focus_add(); }
    });
    let group = move |position: usize, kind: &'static str| view! {
            <div class="board-group plot-grid" data-card-group=kind hidden=move || groups.with(|all| all[position].is_empty())>
                <For each=move || groups.with(|all| all[position].clone()) key=Clone::clone children=move |key: String| {
                    let stored_key = StoredValue::new(key.clone());
                    let card = Signal::derive(move || index.with(|cards| cards.get(&stored_key.get_value()).cloned()));
                    view! { <DashboardCard card_key=key card=card choices=value_series on_move=move_chart on_configure=on_configure on_remove=on_remove /> }
                } />
                {(position == 0).then(|| view! { <span class="board-gap-illustration" aria-hidden="true"></span> })}
            </div>
    };
    let tiles = Memo::new(move |_| {
        let all = cards.get();
        let prefs = current.get();
        let placed = arrange(&rows.get(), &all, &defaults.get(), &prefs);
        let placed: std::collections::BTreeSet<_> = placed.into_iter().map(|card| card.key).collect();
        all.into_iter().filter(|card| {
            let on_board = placed.contains(&card.key);
            if prefs.card_display(&card.key) == CardDisplay::Distribution { !on_board || !show_card(card, &prefs) }
            else { !on_board && show_card(card, &prefs) }
        }).map(|card| {
            let title = prefs.titles.get(&card.key).cloned().unwrap_or(card.name);
            let name = if let Some(format) = title_format { format.run(title) } else { title };
            (card.detail, card.key, name)
        }).collect::<Vec<_>>()
    });
    view! {
        <section class="board" aria-label=move || t("ui.board.label")>
            <div class="board-cards" data-row="dashboard" node_ref=board_cards
                data-share-row=move || (packed.get().charts > 0).then_some("")
                data-illustration=move || packed.get().illustration.then_some("")
                style:--reading-rows=move || packed.get().readings.to_string()
                style:--history-rows=move || packed.get().charts.to_string()
                style:--last-reading-count=move || packed.get().occupied.to_string()>
                {group(0, "values")}{group(1, "history")}
            </div>
        </section>
        {move || edit_chart.get().map(|(key, initial)| {
            let can_distribute = distribution.is_some_and(|check| check.run(key.clone().unwrap_or_default()));
            let preset_title = key.as_ref().filter(|key| !untrack(layout).custom.contains_key(*key)).and_then(|key| {
                cards.with_untracked(|all| all.iter().find(|card| &card.key == key)
                    .map(|card| (card.name.clone(), card.series.clone())))
            });
            view! {
            <ChartEditor creating=key.is_none() preset_key=key.unwrap_or_default()
                initial=initial preset_title=preset_title options=series value_options=value_series
                on_preview=on_preview can_distribute=can_distribute tile_distribution=distribution
                on_reset=Callback::new(move |()| { edit_chart.set(None); update_layout(|d| *d = d.reset()); })
                tiles=tiles.into()
                on_tile_defaults=Callback::new(move |key: String| {
                    let prefs = read_layout();
                    let series = prefs.chart_series.get(&key).or_else(|| prefs.custom.get(&key)).cloned()
                        .or_else(|| cards.with_untracked(|all| all.iter().find(|card| card.key == key).map(|card| card.series.clone())))
                        .unwrap_or_default();
                    ChartEdit {
                        display: prefs.card_display(&key), daily_extrema: prefs.card_daily_extrema(&key),
                        feature_value: prefs.feature_value.get(&key).copied(),
                        feature_label: prefs.card_feature_label(&key),
                        sum: prefs.card_sums.get(&key).copied(), series, ..ChartEdit::default()
                    }
                })
                on_add_tile=Callback::new(move |(key, values): (String, ChartEdit)| {
                    let mut next = read_layout();
                    next.set_card_display(&key, values.display);
                    next.set_card_daily_extrema(&key, values.daily_extrema);
                    next.set_card_feature(&key, values.feature_value);
                    next.set_card_feature_label(&key, values.feature_label);
                    next.set_card_sum(&key, values.sum);
                    next.hidden.retain(|k| k != &key);
                    if !defaults.get_untracked().contains(&key) && !next.added.contains(&key) { next.added.push(key.clone()); }
                    edit_chart.set(None);
                    apply(next, Some((key, "[data-chart-grip]")));
                }) on_save=save_series on_cancel=Callback::new(move |()| {
                if let Some((Some(key), _)) = edit_chart.get_untracked() {
                    edit_chart.set(None);
                    focus_chart(key, "[data-chart-menu]");
                } else {
                    edit_chart.set(None);
                    focus_add();
                }
            }) />
            }
        })}
    }
}
