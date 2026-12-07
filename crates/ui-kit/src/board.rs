//! The configurable overview: cards in rows under their headings. The application names every
//! card, its initial group and its default size. The board saves each change to the user profile.
//! card, its initial group and its default size. The board saves each change to the user profile.

use crate::chart_editor::{ChartEdit, ChartEditor};
use crate::board_move::ChartGrip;
use crate::charts::BoardChartActions;
use crate::text::{abbreviated, t, tf};
use crate::view::{Layout, Level, Size, layout, level, stored, update_layout};
use leptos::prelude::*;
use leptos::context::Provider;
use wasm_bindgen::JsCast;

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
    pub size: Size,
    pub view: ViewFn,
}

/// A recorded series an own chart can show: its key, its name, the part it belongs to and its unit.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesOption {
    pub key: String,
    pub name: String,
    pub part: String,
    pub unit: String,
}

/// The row of the own charts; an application names it among its rows to give it a heading.
pub const CUSTOM_ROW: &str = "custom";

/// One placed card: the card, its size, and whether it is new since the user's last change.
struct Placed {
    card: Card,
    size: Size,
    new: bool,
}

/// The cards of each row in their order, the hidden cards, and the number of stored keys the
/// application no longer offers (a part that left the installation).
fn arrange(rows: &[Row], cards: &[Card], defaults: &[String], layout: &Layout) -> (Vec<(Row, Vec<Placed>)>, Vec<Card>, usize) {
    // an own chart of the draft has its card once the layout is stored; until then a card says so
    let pending: Vec<Card> = layout
        .custom
        .keys()
        .filter(|k| !cards.iter().any(|c| c.key == **k))
        .map(|k| Card {
            key: k.clone(),
            row: CUSTOM_ROW,
            name: layout.titles.get(k).cloned().unwrap_or_else(|| t("ui.board.custom")),
            detail: String::new(),
            series: layout.custom[k].clone(),
            size: Size::Medium,
            view: ViewFn::from(|| view! { <article class="card"><header><h3>{t("ui.board.custom")}</h3></header><p class="context">{t("ui.board.custom_pending")}</p></article> }.into_any()),
        })
        .collect();
    let cards: Vec<Card> = cards.iter().cloned().chain(pending).collect();
    let cards = cards.as_slice();
    let find = |key: &str| cards.iter().find(|c| c.key == key);
    let mut shown: Vec<&Card> = defaults.iter().filter(|k| !layout.hidden.contains(k)).filter_map(|k| find(k)).collect();
    for key in &layout.added {
        if let Some(card) = find(key).filter(|c| !shown.iter().any(|s| s.key == c.key) && !layout.hidden.contains(&c.key)) {
            shown.push(card);
        }
    }
    let hidden: Vec<Card> = layout.hidden.iter().filter_map(|k| find(k).cloned()).collect();
    let known = |key: &String| cards.iter().any(|c| c.key == *key);
    let missing = layout.hidden.iter().chain(layout.added.iter()).filter(|k| !known(k)).count();
    let changed = layout.changed();
    let arranged = rows
        .iter()
        .map(|row| {
            let mut members: Vec<&Card> = shown.iter().copied().filter(|c| {
                layout.chart_groups.get(&c.key).filter(|group| rows.iter().any(|r| r.id == group.as_str())).map(String::as_str).unwrap_or(c.row) == row.id
            }).collect();
            if let Some(order) = layout.order.get(row.id) {
                let place = |c: &Card| order.iter().position(|k| *k == c.key).unwrap_or(usize::MAX);
                members.sort_by_key(|c| place(c));
            }
            let placed = members
                .into_iter()
                .map(|c| Placed {
                    card: c.clone(),
                    size: if is_chart(&c.key) { Size::Medium } else { layout.size.get(&c.key).copied().unwrap_or(c.size) },
                    new: changed && !layout.known.is_empty() && defaults.contains(&c.key) && !layout.known.contains(&c.key),
                })
                .collect();
            (row.clone(), placed)
        })
        .collect();
    (arranged, hidden, missing)
}

/// Moves a card one place within its row of the draft.
fn shift(draft: &mut Layout, row: &'static str, order: Vec<String>, key: &str, by: isize) {
    let mut order = order;
    let Some(at) = order.iter().position(|k| k == key) else { return };
    let to = at as isize + by;
    if to < 0 || to as usize >= order.len() {
        return;
    }
    order.swap(at, to as usize);
    draft.order.insert(row.to_owned(), order);
}

fn is_chart(key: &str) -> bool {
    key.starts_with("chart:") || key.starts_with("custom:")
}

fn forget_chart(layout: &mut Layout, key: &str) {
    for order in layout.order.values_mut() { order.retain(|item| item != key); }
    layout.order.retain(|_, order| !order.is_empty());
    layout.added.retain(|item| item != key);
    if layout.custom.remove(key).is_none() && !layout.hidden.iter().any(|item| item == key) {
        layout.hidden.push(key.into());
    }
    layout.titles.remove(key);
    layout.chart_groups.remove(key);
    layout.chart_series.remove(key);
    layout.series_off.remove(key);
    layout.series_on.remove(key);
    layout.size.remove(key);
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

#[component]
fn ChartName(value: String, save: Callback<(String, bool)>, close: Callback<bool>) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    let timer = StoredValue::new_local(None::<TimeoutHandle>);
    let clear = move || {
        if let Some(Some(handle)) = timer.try_get_value() { handle.clear(); }
        let _ = timer.try_set_value(None);
    };
    on_cleanup(clear);
    let finish = move |focus: bool| {
        clear();
        if let Some(field) = input.get_untracked() {
            let name = field.value().trim().to_owned();
            if !name.is_empty() { save.run((name, false)); }
        }
        close.run(focus);
    };
    view! {
        <div class="chart-rename">
            <input type="text" data-chart-title-input="" node_ref=input prop:value=value maxlength="200"
                aria-label=t("ui.editor.title")
                on:input=move |ev| {
                    clear();
                    let name = event_target_value(&ev).trim().to_owned();
                    if !name.is_empty() {
                        timer.set_value(set_timeout_with_handle(move || save.run((name, true)), std::time::Duration::from_millis(900)).ok());
                    }
                }
                on:blur=move |_| finish(false)
                on:keydown=move |event| match event.key().as_str() {
                    "Escape" => { event.prevent_default(); clear(); close.run(true); }
                    "Enter" => { event.prevent_default(); finish(true); }
                    _ => {}
                } />
        </div>
    }
}


#[component]
pub fn Board(
    rows: Signal<Vec<Row>>,
    cards: Signal<Vec<Card>>,
    /// The keys of the default of the current level, in their order.
    defaults: Signal<Vec<String>>,
    editing: RwSignal<bool>,
    /// The series an own chart may show; empty where the application offers none.
    #[prop(optional, into)]
    series: Signal<Vec<SeriesOption>>,
) -> impl IntoView {
    let confirm_reset = RwSignal::new(false);
    let edit_chart = RwSignal::new(None::<(Option<String>, ChartEdit)>);
    let rename = RwSignal::new(None::<(String, String)>);
    // the number of own changes kept when the level changes
    let kept = RwSignal::new(None::<usize>);
    Effect::new(move |was: Option<Option<Level>>| {
        let now = stored().is_some().then(level);
        if let (Some(Some(before)), Some(after)) = (was, now) {
            if before != after {
                let count = layout().changes();
                kept.set((count > 0).then_some(count));
            }
        }
        now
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
    let move_chart = Callback::new(move |(from, to, after): (String, String, bool)| {
        if from == to { return; }
        let mut next = read_layout();
        let (groups, _, _) = arrange(&rows.get_untracked(), &cards.get_untracked(), &defaults.get_untracked(), &next);
        let Some((row, members)) = groups.iter().find(|(_, cards)| cards.iter().any(|p| p.card.key == to)) else { return };
        let Some(source) = groups.iter().flat_map(|(_, cards)| cards).find(|p| p.card.key == from) else { return };
        for order in next.order.values_mut() { order.retain(|k| k != &from); }
        if row.id == source.card.row { next.chart_groups.remove(&from); }
        else { next.chart_groups.insert(from.clone(), row.id.into()); }
        let mut order: Vec<_> = members.iter().map(|p| p.card.key.clone()).filter(|k| k != &from).collect();
        let Some(index) = order.iter().position(|k| k == &to) else { return };
        order.insert(index + usize::from(after), from.clone());
        next.order.insert(row.id.into(), order);
        apply(next, Some((from, "[data-chart-grip]")));
    });
    let click = move |event: leptos::ev::MouseEvent| {
        let Some(button) = event.target().and_then(|node| node.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| el.closest("button[data-board-action]").ok().flatten()) else { return };
        let action = button.get_attribute("data-board-action").unwrap_or_default();
        if action == "add" {
            edit_chart.set(Some((None, ChartEdit { title: String::new(), series: Vec::new() })));
            return;
        }
        let Some(key) = button.closest(".slot[data-plot]").ok().flatten().and_then(|slot| slot.get_attribute("data-card")) else { return };
        let mut next = read_layout();
        let Some(card) = cards.get_untracked().into_iter().find(|c| c.key == key) else { return };
        let name = next.titles.get(&key).cloned().unwrap_or(card.name);
        match action.as_str() {
            "rename" => { rename.set(Some((key.clone(), name))); focus_chart(key, "[data-chart-title-input]"); }
            "configure" => {
                let selected = next.chart_series.get(&key).or_else(|| next.custom.get(&key)).cloned().unwrap_or(card.series);
                edit_chart.set(Some((Some(key), ChartEdit { title: name, series: selected })));
            }
            "remove" => { forget_chart(&mut next, &key); apply(next, None); }
            _ => {}
        }
    };
    let save_series = Callback::new(move |values: ChartEdit| {
        let Some((key, _)) = edit_chart.get_untracked() else { return };
        let mut next = read_layout();
        let creating = key.is_none();
        let key = if let Some(key) = key {
            next.series_off.remove(&key);
            next.series_on.remove(&key);
            next.chart_series.insert(key.clone(), values.series);
            key
        } else {
            let key = (1..).map(|n| format!("custom:{n}")).find(|k| !next.custom.contains_key(k)).unwrap();
            next.custom.insert(key.clone(), values.series);
            next.added.push(key.clone());
            key
        };
        next.titles.insert(key.clone(), values.title);
        if creating { edit_chart.set(None); }
        apply(next, creating.then_some((key, "[data-board-action=rename]")));
    });
    let board = move || {
        let rows = rows.get();
        let cards = cards.get();
        let defaults = defaults.get();
        let layout = current.get();
        let (arranged, hidden, missing) = arrange(&rows, &cards, &defaults, &layout);
        let first_charts = arranged.iter().find(|(_, cards)| cards.iter().any(|p| is_chart(&p.card.key))).map(|(row, _)| row.id);
        let available = !series.get().is_empty();
        let add_chart = || view! {
            <button type="button" class="chart-add" data-board-action="add">{t("ui.board.custom_add")}</button>
        };
        let edit = editing.get();
        let sections = arranged
            .into_iter()
            .filter(|(_, placed)| !placed.is_empty())
            .map(|(row, placed)| {
                let order: Vec<String> = placed.iter().map(|p| p.card.key.clone()).collect();
                let count = placed.len();
                let tracks: usize = placed.iter().map(|p| if p.size == Size::Small { 1 } else { 2 }).sum();
                let slots = placed
                    .into_iter()
                    .enumerate()
                    .map(|(index, p)| {
                        let key = p.card.key.clone();
                        let plot = is_chart(&key);
                        let tools = (edit && !plot).then(|| {
                            let (back, forward, hide, size_key) = (key.clone(), key.clone(), key.clone(), key.clone());
                            let (order_back, order_forward) = (order.clone(), order.clone());
                            let row_id = row.id;
                            let default_size = p.card.size;
                            view! {
                                <div class="edit">
                                    <button type="button" disabled={index == 0} on:click=move |_| update_layout(|d| shift(d, row_id, order_back.clone(), &back, -1))>{t("ui.board.forward")}</button>
                                    <button type="button" disabled={index + 1 == count} on:click=move |_| update_layout(|d| shift(d, row_id, order_forward.clone(), &forward, 1))>{t("ui.board.back")}</button>
                                    <button type="button" on:click=move |_| update_layout(|d| {
                                        if d.added.contains(&hide) {
                                            d.added.retain(|k| *k != hide);
                                        } else if !d.hidden.contains(&hide) {
                                            d.hidden.push(hide.clone());
                                        }
                                    })>{t("ui.board.hide")}</button>
                                    <label class="size">
                                        <span>{t("ui.board.size")}</span>
                                        <select on:change=move |ev| {
                                            let code = event_target_value(&ev);
                                            let Some(size) = Size::ALL.into_iter().find(|s| s.code() == code) else { return };
                                            update_layout(|d| {
                                                if size == default_size {
                                                    d.size.remove(&size_key);
                                                } else {
                                                    d.size.insert(size_key.clone(), size);
                                                }
                                            });
                                        }>
                                            {Size::ALL.into_iter().map(|s| view! { <option value=s.code() selected={s == p.size}>{s.name()}</option> }).collect_view()}
                                        </select>
                                    </label>
                                </div>
                            }
                        });
                        let draw = p.card.view;
                        let view = if plot {
                            view! { <Provider value=BoardChartActions(key.clone())>{draw.run()}</Provider> }.into_any()
                        } else { draw.run() };
                        let grip = plot.then(|| view! {
                            <ChartGrip key=key.clone() label=tf("ui.board.move_chart", &[("name", p.card.name.clone())]) on_move=move_chart />
                        });
                        let chart_key = StoredValue::new(key.clone());
                        view! {
                            <div class="slot" data-card=key.clone() data-size=p.size.code() data-plot=plot.then_some("") data-new=p.new.then_some("true")>
                                {p.new.then(|| view! { <span class="new-mark">{t("ui.board.new")}</span> })}
                                {view}
                                {grip}
                                {move || rename.get().filter(|(key, _)| *key == chart_key.get_value()).map(|(_, name)| {
                                    let close = Callback::new(move |focus: bool| {
                                        rename.set(None);
                                        if focus { focus_chart(chart_key.get_value(), "[data-board-action=rename]"); }
                                    });
                                    let save = Callback::new(move |(value, keep_focus): (String, bool)| {
                                        let key = chart_key.get_value();
                                        let mut next = read_layout();
                                        if next.titles.get(&key) == Some(&value) { return; }
                                        next.titles.insert(key.clone(), value.clone());
                                        if keep_focus { rename.set(Some((key.clone(), value))); }
                                        let focus = keep_focus.then_some((key, "[data-chart-title-input]"));
                                        apply(next, focus);
                                    });
                                    view! { <ChartName value=name save=save close=close /> }
                                })}
                                {tools}
                            </div>
                        }
                    })
                    .collect_view();
                view! {
                    <section class="board-group" data-group=row.id aria-labelledby=format!("row-{}", row.id) style:--group-tracks=tracks.to_string()>
                        <div class="board-group-head">
                            <h2 class="board-row" id=format!("row-{}", row.id)>{abbreviated(&row.title)}</h2>
                            {(available && first_charts == Some(row.id)).then(add_chart)}
                        </div>
                        <div class="board-cards" data-row=row.id>{slots}</div>
                    </section>
                }
            })
            .collect_view();
        let shown_keys: Vec<String> = {
            let (arranged, _, _) = arrange(&rows, &cards, &defaults, &layout);
            arranged.into_iter().flat_map(|(_, p)| p.into_iter().map(|p| p.card.key)).collect()
        };
        let addable: Vec<Card> = cards.iter().filter(|c| !shown_keys.contains(&c.key) && !layout.hidden.contains(&c.key)).cloned().collect();
        let editor = edit.then(|| {
            let hidden_list = (!hidden.is_empty()).then(|| {
                view! {
                    <section class="card hidden-cards" data-size="m">
                        <h3>{t("ui.board.hidden")}</h3>
                        <ul>
                            {hidden
                                .into_iter()
                                .map(|c| {
                                    let key = c.key.clone();
                                    view! { <li><span>{abbreviated(&c.name)}</span><button type="button" on:click=move |_| update_layout(|d| d.hidden.retain(|k| *k != key))>{t("ui.board.show")}</button></li> }
                                })
                                .collect_view()}
                        </ul>
                    </section>
                }
            });
            let add_list = (!addable.is_empty()).then(|| view! {
                <section class="card add-cards">
                    <h3>{t("ui.board.add")}</h3>
                    <ul>
                        {addable
                            .into_iter()
                            .map(|c| {
                                let key = c.key.clone();
                                view! {
                                    <li>
                                        <span>{abbreviated(&c.name)}<small>{abbreviated(&c.detail)}</small></span>
                                        <button type="button" on:click=move |_| update_layout(|d| d.added.push(key.clone()))>{t("ui.board.add_one")}</button>
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                </section>
            });
            let gone = (missing > 0).then(|| view! { <p class="message info">{tf("ui.board.missing", &[("count", missing.to_string())])}</p> });
            view! {
                {gone}
                <div class="board-cards editor-cards">{hidden_list}{add_list}</div>
            }
        });
        view! {
            {editor}
            {(available && first_charts.is_none()).then(add_chart)}
            {sections}
        }
    };
    let on_server = move || stored().is_some_and(|s| s.on_server);
    let user = move || stored().map(|s| s.user).unwrap_or_default();
    view! {
        <Show when=move || editing.get()>
            <div class="edit-bar" role="region" aria-label=move || t("ui.board.customize")>
                <p>
                    {move || if on_server() { tf("ui.board.edit_title", &[("user", user())]) } else { t("ui.board.browser_only") }}
                </p>
                <Show
                    when=move || confirm_reset.get()
                    fallback=move || view! { <button type="button" on:click=move |_| confirm_reset.set(true)>{t("ui.board.reset")}</button> }
                >
                    <p class="confirm" role="alertdialog">
                        {move || tf("ui.board.reset_question", &[("level", level().name())])}
                        " "
                        <button type="button" class="primary" on:click=move |_| {
                            confirm_reset.set(false);
                            update_layout(|d| *d = d.reset());
                        }>{t("ui.board.reset_confirm")}</button>
                        <button type="button" on:click=move |_| confirm_reset.set(false)>{t("ui.board.cancel")}</button>
                    </p>
                </Show>
                <button type="button" class="primary" on:click=move |_| editing.set(false)>{t("ui.board.done")}</button>
            </div>
        </Show>
        {move || kept.get().map(|count| view! { <p class="message info" role="status">{tf("ui.level.kept", &[("count", count.to_string())])}</p> })}
        <section class="board" aria-label=move || t("ui.board.label") data-editing=move || editing.get().to_string() on:click=click>{board}</section>
        {move || edit_chart.get().map(|(key, initial)| view! {
            <ChartEditor creating=key.is_none() initial=initial options=series.get_untracked() on_save=save_series on_cancel=Callback::new(move |()| {
                if let Some((Some(key), _)) = edit_chart.get_untracked() {
                    edit_chart.set(None);
                    focus_chart(key, "[data-chart-menu]");
                } else {
                    edit_chart.set(None);
                    request_animation_frame(|| {
                        if let Ok(Some(el)) = document().query_selector(".board [data-board-action=add]")
                            && let Ok(button) = el.dyn_into::<web_sys::HtmlElement>() { let _ = button.focus(); }
                    });
                }
            }) />
        })}
    }
}
