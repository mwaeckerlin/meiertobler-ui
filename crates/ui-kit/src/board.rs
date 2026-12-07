//! The configurable overview: cards in rows under their headings. The application names every
//! card it can show and the default of the current level; the user moves, sizes, hides and adds
//! cards on a draft that is stored with «Speichern» and dropped with «Abbrechen».

use crate::icons::{Icon, icon};
use crate::text::{abbreviated, t, tf};
use crate::view::{Layout, Level, Size, commit, layout, level, stored};
use leptos::prelude::*;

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

/// The most series of one own chart.
pub const CUSTOM_SERIES: usize = 4;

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
            name: t("ui.board.custom"),
            detail: String::new(),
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
            let mut members: Vec<&Card> = shown.iter().copied().filter(|c| c.row == row.id).collect();
            if let Some(order) = layout.order.get(row.id) {
                let place = |c: &Card| order.iter().position(|k| *k == c.key).unwrap_or(usize::MAX);
                members.sort_by_key(|c| place(c));
            }
            let placed = members
                .into_iter()
                .map(|c| Placed {
                    card: c.clone(),
                    size: layout.size.get(&c.key).copied().unwrap_or(c.size),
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
    let draft = RwSignal::new(Layout::default());
    let failure = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let confirm_reset = RwSignal::new(false);
    let chosen = RwSignal::new(Vec::<String>::new());
    let series_search = RwSignal::new(String::new());
    let search_term = Memo::new(move |_| series_search.get().trim().to_lowercase());
    // a new edit starts from the stored layout
    Effect::new(move |was: Option<bool>| {
        let now = editing.get();
        if now && was != Some(true) {
            draft.set(layout());
            failure.set(None);
            confirm_reset.set(false);
            chosen.set(Vec::new());
            series_search.set(String::new());
        }
        now
    });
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
        let l = if editing.get() { draft.get() } else { layout() };
        Layout { series_off: Default::default(), series_on: Default::default(), single: Vec::new(), references: Vec::new(), visits: 0, chosen: false, ..l }
    });
    let save = move |next: Layout| {
        busy.set(true);
        failure.set(None);
        let mut next = next;
        next.known = defaults.get_untracked();
        commit(next, move |result: Result<(), String>| {
            busy.set(false);
            match result {
                Ok(()) => editing.set(false),
                Err(message) => failure.set(Some(message)),
            }
        });
    };
    let board = move || {
        let rows = rows.get();
        let cards = cards.get();
        let defaults = defaults.get();
        let layout = current.get();
        let (arranged, hidden, missing) = arrange(&rows, &cards, &defaults, &layout);
        let edit = editing.get();
        let sections = arranged
            .into_iter()
            .filter(|(_, placed)| !placed.is_empty())
            .map(|(row, placed)| {
                let order: Vec<String> = placed.iter().map(|p| p.card.key.clone()).collect();
                let count = placed.len();
                let slots = placed
                    .into_iter()
                    .enumerate()
                    .map(|(index, p)| {
                        let key = p.card.key.clone();
                        let tools = edit.then(|| {
                            let (back, forward, hide, size_key) = (key.clone(), key.clone(), key.clone(), key.clone());
                            let (order_back, order_forward) = (order.clone(), order.clone());
                            let row_id = row.id;
                            let default_size = p.card.size;
                            view! {
                                <div class="edit">
                                    <button type="button" disabled={index == 0} on:click=move |_| draft.update(|d| shift(d, row_id, order_back.clone(), &back, -1))>{t("ui.board.forward")}</button>
                                    <button type="button" disabled={index + 1 == count} on:click=move |_| draft.update(|d| shift(d, row_id, order_forward.clone(), &forward, 1))>{t("ui.board.back")}</button>
                                    <button type="button" on:click=move |_| draft.update(|d| {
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
                                            draft.update(|d| {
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
                        let view = p.card.view.run();
                        view! {
                            <div class="slot" data-card=key.clone() data-size=p.size.code() data-new=p.new.then_some("true")>
                                {p.new.then(|| view! { <span class="new-mark">{t("ui.board.new")}</span> })}
                                {view}
                                {tools}
                            </div>
                        }
                    })
                    .collect_view();
                view! {
                    <h2 class="board-row" id=format!("row-{}", row.id)>{abbreviated(&row.title)}</h2>
                    <div class="board-cards" data-row=row.id>{slots}</div>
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
                                    view! { <li><span>{abbreviated(&c.name)}</span><button type="button" on:click=move |_| draft.update(|d| d.hidden.retain(|k| *k != key))>{t("ui.board.show")}</button></li> }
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
                                        <button type="button" on:click=move |_| draft.update(|d| d.added.push(key.clone()))>{t("ui.board.add_one")}</button>
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                </section>
            });
            let options = series.get();
            let custom = (!options.is_empty()).then(|| {
                let unit_of = {
                    let options = options.clone();
                    move |key: &String| options.iter().find(|o| o.key == *key).map(|o| o.unit.clone())
                };
                let chosen_unit = Memo::new(move |_| chosen.with(|c| c.first().and_then(|k| unit_of(k))));
                let options: Vec<_> = options.into_iter().map(|option| {
                    let keywords = format!("{} {} {} {}", option.name, option.part, option.unit, option.key).to_lowercase();
                    (option, keywords)
                }).collect();
                let keywords: Vec<_> = options.iter().map(|(_, words)| words.clone()).collect();
                let no_match = Memo::new(move |_| search_term.with(|term| !keywords.iter().any(|words| words.contains(term))));
                view! {
                    <section class="card custom-chart">
                        <h3>{icon(Icon::Settings)}{t("ui.board.custom")}</h3>
                        <p class="context">{tf("ui.board.custom_text", &[("count", CUSTOM_SERIES.to_string())])}</p>
                        <label class="series-search">
                            <span>{t("ui.board.series_search")}</span>
                            <input type="search" prop:value=move || series_search.get()
                                on:input=move |event| series_search.set(event_target_value(&event)) />
                        </label>
                        <div class="choices">
                            {options
                                .into_iter()
                                .map(|(o, keywords)| {
                                    let key = o.key.clone();
                                    let check = key.clone();
                                    let unit = o.unit.clone();
                                    let toggled = o.key.clone();
                                    let change = move |ev: leptos::ev::Event| {
                                        let on = event_target_checked(&ev);
                                        chosen.update(|c| {
                                            c.retain(|k| *k != toggled);
                                            if on {
                                                c.push(toggled.clone());
                                            }
                                        });
                                    };
                                    view! {
                                        <label hidden=move || !search_term.with(|term| keywords.contains(term))>
                                            <input
                                                type="checkbox"
                                                prop:checked=move || chosen.with(|c| c.contains(&check))
                                                disabled=move || {
                                                    chosen.with(|c| !c.contains(&key) && (c.len() >= CUSTOM_SERIES || chosen_unit.get().is_some_and(|u| u != unit)))
                                                }
                                                on:change=change
                                            />
                                            <span>{abbreviated(&o.name)}<small>{abbreviated(&format!("{} · {}", o.part, o.unit))}</small></span>
                                        </label>
                                    }
                                })
                                .collect_view()}
                        </div>
                        <div class="custom-actions">
                        <p role="status" aria-live="polite">
                            {move || if no_match.get() { t("ui.board.no_series_match") } else {
                                tf("ui.board.series_selected", &[("selected", chosen.with(Vec::len).to_string()), ("limit", CUSTOM_SERIES.to_string())])
                            }}
                        </p>
                        <button
                            type="button"
                            disabled=move || chosen.with(Vec::is_empty)
                            on:click=move |_| {
                                let series = chosen.get_untracked();
                                draft.update(|d| {
                                    let key = (1..).map(|n| format!("custom:{n}")).find(|k| !d.custom.contains_key(k)).unwrap_or_default();
                                    d.custom.insert(key.clone(), series);
                                    d.added.push(key);
                                });
                                chosen.set(Vec::new());
                                series_search.set(String::new());
                            }
                        >
                            {t("ui.board.custom_add")}
                        </button>
                        </div>
                    </section>
                }
            });
            let gone = (missing > 0).then(|| view! { <p class="message info">{tf("ui.board.missing", &[("count", missing.to_string())])}</p> });
            view! {
                {gone}
                <div class="board-cards editor-cards">{hidden_list}{add_list}{custom}</div>
            }
        });
        view! {
            {editor}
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
                    fallback=move || view! { <button type="button" disabled=move || busy.get() on:click=move |_| confirm_reset.set(true)>{t("ui.board.reset")}</button> }
                >
                    <p class="confirm" role="alertdialog">
                        {move || tf("ui.board.reset_question", &[("level", level().name())])}
                        " "
                        <button type="button" class="primary" disabled=move || busy.get() on:click=move |_| {
                            confirm_reset.set(false);
                            draft.update(|d| *d = d.reset());
                        }>{t("ui.board.reset_confirm")}</button>
                        <button type="button" on:click=move |_| confirm_reset.set(false)>{t("ui.board.cancel")}</button>
                    </p>
                </Show>
                <button type="button" disabled=move || busy.get() on:click=move |_| editing.set(false)>{t("ui.board.cancel")}</button>
                <button type="button" class="primary" disabled=move || busy.get() on:click=move |_| save(draft.get_untracked())>{t("ui.board.save")}</button>
                {move || failure.get().map(|m| view! { <p class="message error" role="alert">{tf("ui.board.save_failed", &[("reason", m)])}</p> })}
            </div>
        </Show>
        {move || kept.get().map(|count| view! { <p class="message info" role="status">{tf("ui.level.kept", &[("count", count.to_string())])}</p> })}
        // while the draft is being stored, the board takes no input: a change made then would be
        // lost when the stored draft closes the editor
        <section class="board" aria-label=move || t("ui.board.label") data-editing=move || editing.get().to_string() aria-busy=move || busy.get().to_string() inert=move || busy.get()>{board}</section>
    }
}
