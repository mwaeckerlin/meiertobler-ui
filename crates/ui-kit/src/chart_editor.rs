//! A modal editor for the title and ordered readings of one chart.
use crate::board::SeriesOption;
use crate::board_move::ChartGrip;
use crate::icons::{Icon, icon};
use crate::text::{abbreviated, t, tf};
use crate::view::{CardDisplay, Level, level};
use leptos::{html, prelude::*};
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::JsCast;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChartEdit {
    pub title: Option<String>,
    pub series: Vec<String>,
    pub display: CardDisplay,
    pub daily_extrema: bool,
    pub x: Option<String>,
}

fn part_key(key: &str) -> &str {
    key.rsplit_once('/').map_or(key, |(part, _)| part)
}

fn source_labels(options: &[SeriesOption]) -> BTreeMap<&str, String> {
    let sources: BTreeMap<_, _> = options.iter().map(|o| (part_key(&o.key), o)).collect();
    let mut counts = BTreeMap::<&str, usize>::new();
    for source in sources.values() { *counts.entry(&source.part).or_default() += 1; }
    sources.into_iter().map(|(id, source)| {
        let label = if counts[source.part.as_str()] > 1 {
            let number = source.part_number.map(|n| n.to_string());
            format!("{} · {}", source.part, number.as_deref().unwrap_or(id))
        } else { source.part.clone() };
        (id, label)
    }).collect()
}

/// Name one reading with its source, or name the sources compared by several readings.
pub fn selection_title(keys: &[String], options: &[SeriesOption]) -> String {
    let labels = source_labels(options);
    let mut seen = BTreeSet::new();
    let mut parts = Vec::new();
    let selected: Vec<_> = keys.iter().filter_map(|key| options.iter().find(|o| &o.key == key)).collect();
    if let [one] = selected.as_slice() { return format!("{} · {}", labels[part_key(&one.key)], one.name); }
    for option in selected {
        let id = part_key(&option.key);
        if seen.insert(id) { parts.push(labels[id].as_str()); }
    }
    parts.join(" · ")
}

#[derive(Clone, PartialEq)]
struct Group {
    id: String,
    label: String,
    keys: Vec<String>,
}

fn groups(options: &[SeriesOption]) -> Vec<Group> {
    let labels = source_labels(options);
    let mut grouped = BTreeMap::<(&str, &str), Vec<String>>::new();
    for option in options {
        let id = part_key(&option.key);
        grouped.entry((&labels[id], id)).or_default().push(option.key.clone());
    }
    grouped.into_iter().map(|((label, id), keys)| Group {
        id: id.into(), label: label.into(), keys,
    }).collect()
}

fn current_value(row: Memo<Option<SeriesOption>>) -> impl IntoView {
    let text = move || row.with(|r| r.as_ref().and_then(|o| o.current_value.clone()));
    view! {
        <span class="chart-editor-value" title=move || text().is_none().then(|| t("ui.chart.no_reading"))>
            {move || text().unwrap_or_else(|| "—".into())}
        </span>
    }
}

fn focus_after_remove(dialog: NodeRef<html::Dialog>, key: Option<String>, search: NodeRef<html::Input>) {
    request_animation_frame(move || {
        let list = dialog.get_untracked().and_then(|d| d.query_selector_all("[data-chosen-series]").ok());
        let button = list.and_then(|items| (0..items.length())
            .filter_map(|i| items.item(i)?.dyn_into::<web_sys::Element>().ok())
            .find(|el| el.get_attribute("data-chosen-series").as_ref() == key.as_ref())
            .and_then(|el| el.query_selector("[data-series-action=remove]").ok().flatten()));
        if let Some(button) = button.and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = button.focus();
        } else if let Some(field) = search.get_untracked() {
            let _ = field.focus();
        }
    });
}

#[component]
pub fn ChartEditor(
    initial: ChartEdit,
    #[prop(optional)] creating: bool,
    options: Signal<Vec<SeriesOption>>,
    value_options: Signal<Vec<SeriesOption>>,
    #[prop(optional_no_strip)] on_preview: Option<Callback<Vec<String>>>,
    #[prop(optional)] can_distribute: bool,
    #[prop(optional_no_strip)] tile_distribution: Option<Callback<String, bool>>,
    tiles: Signal<Vec<(String, String, String)>>,
    #[prop(optional)] on_add_tile: Option<Callback<(String, CardDisplay, bool)>>,
    #[prop(optional)] on_tile_defaults: Option<Callback<String, (CardDisplay, bool, Vec<String>)>>,
    #[prop(optional)] on_reset: Option<Callback<()>>,
    on_save: Callback<ChartEdit>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let heading = if creating { t("ui.board.add_tile") } else { t("ui.card.configure") };
    let dialog_name = heading.clone();
    let last = StoredValue::new(initial.clone());
    let timer = StoredValue::new_local(None::<TimeoutHandle>);
    let stop_timer = move || {
        if let Some(Some(handle)) = timer.try_get_value() { handle.clear(); }
        timer.try_set_value(None);
    };
    on_cleanup(stop_timer);
    let title = RwSignal::new(initial.title.unwrap_or_default());
    let chosen = RwSignal::new(initial.series);
    let x = RwSignal::new(initial.x);
    let display = RwSignal::new(initial.display);
    let daily_extrema = RwSignal::new(initial.daily_extrema);
    let query = RwSignal::new(String::new());
    let tile_mode = RwSignal::new(false);
    let confirm_reset = RwSignal::new(false);
    let tile_key = RwSignal::new(String::new());
    let tile_display = RwSignal::new(CardDisplay::Values);
    let tile_extrema = RwSignal::new(false);
    let tile_series = RwSignal::new(Vec::<String>::new());
    let active_display = move || if tile_mode.get() { tile_display.get() } else { display.get() };
    let offers_distribution = move || {
        if tile_mode.get() {
            tile_distribution.is_some_and(|check| check.run(tile_key.get()))
        } else {
            can_distribute
        }
    };
    let history_options = options;
    let can_choose = |row: &SeriesOption| !row.inactive && (!row.no_reading || level() == Level::Expert);
    let offers_extrema = move || {
        let keys = if tile_mode.get() { tile_series } else { chosen };
        active_display() == CardDisplay::Values && keys.with(|keys|
            history_options.with(|rows| rows.iter().any(|row| can_choose(row) && row.numeric && keys.contains(&row.key))))
    };
    let active_options = move || if display.get() == CardDisplay::Values { value_options } else { history_options };
    let options = Signal::derive(move || active_options().with(|rows| rows.iter()
        .filter(|row| can_choose(row)).cloned().collect::<Vec<_>>()));
    let tile_options = Memo::new(move |_| tiles.with(|all| {
        let mut grouped = BTreeMap::<String, Vec<(String, String)>>::new();
        for (part, key, name) in all {
            grouped.entry(part.clone()).or_default().push((key.clone(), name.clone()));
        }
        grouped
    }));
    let tile_available = move || tile_key.with(|key| {
        !key.is_empty() && tiles.with(|all| all.iter().any(|(_, candidate, _)| candidate == key))
    });
    let tile_can_add = move || tile_available() && tile_series.with(|keys| {
        if keys.is_empty() || tile_display.get() == CardDisplay::Distribution { return true; }
        let options = if tile_display.get() == CardDisplay::Values { value_options } else { history_options };
        options.with(|rows| !keys.iter().all(|key| rows.iter().any(|row| row.inactive && &row.key == key)))
    });
    let terms = Memo::new(move |_| query.get().to_lowercase().split_whitespace().map(str::to_owned).collect::<Vec<_>>());
    let dialog = NodeRef::<html::Dialog>::new();
    let title_input = NodeRef::<html::Input>::new();
    let search_input = NodeRef::<html::Input>::new();
    let results = NodeRef::<html::Div>::new();
    let reset_button = NodeRef::<html::Button>::new();
    let keep_button = NodeRef::<html::Button>::new();
    let show_reset = move |open: bool| {
        confirm_reset.set(open);
        let target = if open { keep_button } else { reset_button };
        request_animation_frame(move || {
            if confirm_reset.try_get_untracked() == Some(open)
                && let Some(button) = target.try_get_untracked().flatten() { let _ = button.focus(); }
        });
    };
    // Keep selected readings identifiable across both displays. The picker itself offers the
    // readings available for the current display and user level.
    let catalogue = Memo::new(move |_| {
        let mut rows = BTreeMap::new();
        let other = if display.get() == CardDisplay::Values { history_options } else { value_options };
        other.with(|all| chosen.with(|selected| {
            for item in all.iter().filter(|row| can_choose(row) && selected.contains(&row.key)) {
                rows.insert(item.key.clone(), item.clone());
            }
        }));
        active_options().with(|all| {
            for item in all.iter().filter(|row| row.inactive) { rows.remove(&item.key); }
        });
        options.with(|all| rows.extend(all.iter().map(|o| (o.key.clone(), o.clone()))));
        rows
    });
    let group_list = Memo::new(move |_| options.with(|all| groups(all)));
    let choice = move |key: StoredValue<String>| Memo::new(move |_| catalogue.with(|opts| key.with_value(|k| opts.get(k).cloned())));
    // The complete order is persisted. Other levels' readings remain in it even while unavailable to select.
    let visible = Memo::new(move |_| chosen.with(|keys| catalogue.with(|available|
        keys.iter().filter(|key| available.contains_key(*key)).cloned().collect::<Vec<_>>())));
    let auto_title = Memo::new(move |_| chosen.with(|keys| catalogue.with(|opts|
        selection_title(keys, &opts.values().cloned().collect::<Vec<_>>()))));
    let publish = move || {
        let series = chosen.get_untracked();
        let entered = title.get_untracked();
        let title = (!entered.trim().is_empty()).then(|| entered.trim().to_owned());
        let next = ChartEdit { title, series, display: display.get_untracked(), daily_extrema: daily_extrema.get_untracked(), x: x.get_untracked() };
        if creating || last.with_value(|previous| *previous != next) {
            last.set_value(next.clone());
            on_save.run(next);
        }
    };
    let changed = move || { if !creating { publish(); } };
    let change_display = move |next| {
        if tile_mode.get_untracked() { tile_display.set(next); } else { display.set(next); changed(); }
    };
    let keywords = Memo::new(move |_| options.with(|all| all.iter().map(|o| (
        o.key.clone(), format!("{} {} {} {} {}", o.name, o.part, o.search_aliases, o.unit, o.key).to_lowercase()
    )).collect::<BTreeMap<_, _>>()));
    let hits = Memo::new(move |_| terms.with(|tokens| keywords.with(|words| words.iter()
        .filter(|(_, text)| tokens.iter().all(|term| text.contains(term)))
        .map(|(key, _)| key.clone()).collect::<BTreeSet<_>>())));
    let search_toggles = RwSignal::new(BTreeMap::<String, bool>::new());
    let expanded = RwSignal::new(BTreeSet::<String>::new());
    let group_open = move |id: &str| if terms.with(Vec::is_empty) {
        expanded.with(|groups| groups.contains(id))
    } else {
        search_toggles.with(|states| states.get(id).copied().unwrap_or(true))
    };
    if let Some(preview) = on_preview {
        let preview_keys = Memo::new(move |_| {
            if tile_mode.get() || display.get() == CardDisplay::Distribution { return Vec::new(); }
            let mut keys: BTreeSet<_> = visible.get().into_iter().collect();
            if let Some(key) = x.get() { keys.insert(key); }
            hits.with(|found| group_list.with(|groups| {
                for group in groups.iter().filter(|group| group_open(&group.id)) {
                    keys.extend(group.keys.iter().filter(|key| found.contains(*key)).cloned());
                }
            }));
            keys.into_iter().collect::<Vec<_>>()
        });
        Effect::new(move |_| preview.run(preview_keys.get()));
        on_cleanup(move || preview.run(Vec::new()));
    }
    let available_group = move |id: String| {
        let group = StoredValue::new(id.clone());
        let details = Memo::new(move |_| group_list.with(|all| group.with_value(|id| all.iter().find(|g| &g.id == id).cloned())));
        let keys = Memo::new(move |_| details.with(|g| g.as_ref().map(|g| g.keys.clone()).unwrap_or_default()));
        let label = move || details.with(|g| g.as_ref().map(|g| g.label.clone()).unwrap_or_default());
        let all_label = move || tf("ui.editor.group_readings", &[("name", label())]);
        let panel_id = format!("series-group-{id}");
        let controls = panel_id.clone();
        let open = Memo::new(move |_| group.with_value(|id| group_open(id)));
        let count = Memo::new(move |_| chosen.with(|current| keys.with(|all| all.iter().filter(|k| current.contains(k)).count())));
        let total = move || keys.with(Vec::len);
        let reading = move |key: String| {
            let current = StoredValue::new(key.clone());
            let row = choice(current);
            let missing = move || row.with(|r| r.as_ref().is_some_and(|o| o.no_reading));
            view! {
                <label data-option="" data-no-reading=move || missing().then_some("") hidden=move || hits.with(|matches| current.with_value(|k| !matches.contains(k)))>
                    <input type="checkbox" value=key
                        aria-label=move || row.with(|r| r.as_ref().filter(|o| o.no_reading).map(|o| format!("{} · {}", o.name, t("ui.chart.no_reading"))))
                        prop:checked=move || chosen.with(|all| current.with_value(|k| all.contains(k)))
                        on:change=move |event| {
                            let check = event_target_checked(&event);
                            chosen.update(|selected| current.with_value(|k| {
                                if check && !selected.contains(k) { selected.push(k.clone()); }
                                else if !check { selected.retain(|v| v != k); }
                            }));
                            changed();
                        } />
                    <span class="chart-editor-reading">
                        <span>{move || row.with(|r| r.as_ref().map(|o| abbreviated(&o.name)))}</span>
                        {current_value(row)}
                    </span>
                </label>
            }
        };
        view! {
            <fieldset data-series-group=id aria-label=label hidden=move || hits.with(|found| keys.with(|all| !all.iter().any(|k| found.contains(k))))>
                <legend>
                    <span class="series-group-heading">
                        <button type="button" aria-expanded=move || open.get().to_string() aria-controls=controls
                            on:click=move |_| {
                                let next = !open.get_untracked();
                                if terms.with_untracked(Vec::is_empty) {
                                    expanded.update(|groups| {
                                        if next { groups.insert(group.get_value()); } else { groups.remove(&group.get_value()); }
                                    });
                                }
                                else { search_toggles.update(|states| { states.insert(group.get_value(), next); }); }
                            }>
                            {icon(Icon::Chevron)}<span>{move || abbreviated(&label())}</span>
                        </button>
                        <label class="series-group-check" title=all_label>
                            <input type="checkbox" aria-label=all_label data-group-check=""
                                prop:checked=move || count.get() == total() prop:indeterminate={move || count.get() > 0 && count.get() < total()}
                                on:change=move |event| {
                                    let include = event_target_checked(&event);
                                    chosen.update(|selected| keys.with_untracked(|all| {
                                        if include {
                                            for key in all { if !selected.contains(key) { selected.push(key.clone()); } }
                                        } else { selected.retain(|key| !all.contains(key)); }
                                    }));
                                    changed();
                                } />
                        </label>
                    </span>
                </legend>
                <div id=panel_id hidden=move || !open.get()>
                    <For each=move || keys.get() key=Clone::clone children=reading />
                </div>
            </fieldset>
        }
    };
    let no_results = move || hits.with(BTreeSet::is_empty);
    // showModal makes the rest of the application inert and the browser restores the opener at close.
    dialog.on_load(move |node| {
        if node.show_modal().is_ok() && let Some(input) = title_input.get_untracked() { let _ = input.focus(); }
    });
    let close = move || {
        stop_timer();
        changed();
        if let Some(node) = dialog.get_untracked() { node.close(); }
        on_cancel.run(());
    };
    let dismiss = move || {
        if confirm_reset.get_untracked() { show_reset(false); } else { close(); }
    };
    let backdrop_pressed = StoredValue::new(false);
    let outside_dialog = move |x: i32, y: i32| dialog.get_untracked().is_some_and(|node| {
        let bounds = node.get_bounding_client_rect();
        let (x, y) = (f64::from(x), f64::from(y));
        x < bounds.left() || x >= bounds.right() || y < bounds.top() || y >= bounds.bottom()
    });
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if creating && tile_mode.get_untracked() {
            if !untrack(tile_can_add) { return; }
            let key = tile_key.get_untracked();
            if let Some(add) = on_add_tile {
                if let Some(node) = dialog.get_untracked() { node.close(); }
                add.run((key, tile_display.get_untracked(), tile_extrema.get_untracked()));
            }
            return;
        }
        if creating && !visible.with_untracked(Vec::is_empty) {
            if let Some(node) = dialog.get_untracked() { node.close(); }
            publish();
        } else { changed(); }
    };
    let reorder = Callback::new(move |(from, to, after): (String, String, bool)| {
        if from == to { return; }
        if chosen.try_update(|keys| {
            let (Some(i), Some(j)) = (keys.iter().position(|k| k == &from), keys.iter().position(|k| k == &to)) else { return false };
            let item = keys.remove(i);
            keys.insert(j - usize::from(i < j) + usize::from(after), item);
            true
        }) == Some(true) {
            changed();
        }
    });
    let selected_row = move |key: String| {
        let row_key = StoredValue::new(key.clone());
        let row = choice(row_key);
        let name = move || row.with(|o| o.as_ref().map(|o| o.name.clone()).unwrap_or_else(|| row_key.get_value()));
        let missing = move || row.with(|o| o.as_ref().is_some_and(|o| o.no_reading));
        let subtitle = move || row.with(|o| o.as_ref().map(|o| {
            group_list.with(|groups| groups.iter().find(|group| group.id == part_key(&o.key))
                .map(|g| g.label.clone()).unwrap_or_else(|| o.part.clone()))
        }).unwrap_or_else(|| t("ui.editor.unavailable")));
        let label = move || format!("{}, {}", name(), subtitle());
        let move_label = Signal::derive(move || tf("ui.board.move_chart", &[("name", label())]));
        let remove_label = move || tf("ui.editor.remove", &[("name", label())]);
        let remove = move |_| {
            let key = row_key.get_value();
            let next = visible.with_untracked(|rows| rows.iter().position(|s| s == &key)
                .and_then(|i| rows.get(i+1).or_else(|| i.checked_sub(1).and_then(|prev| rows.get(prev)))).cloned());
            chosen.update(|v| v.retain(|s| s != &key));
            changed();
            focus_after_remove(dialog, next, search_input);
        };
        view! {
            <li data-chosen-series=key data-no-reading=move || missing().then_some("")>
                <span class="chart-editor-reading"><span>{move || abbreviated(&name())}</span><small>{move || abbreviated(&subtitle())}</small></span>
                {current_value(row)}
                <span class="chart-editor-actions">
                    <button type="button" data-series-action="remove" aria-label=remove_label title=remove_label on:click=remove>{icon(Icon::Close)}</button>
                    <ChartGrip key=row_key.get_value() label=move_label on_move=reorder />
                </span>
            </li>
        }
    };
    view! {
        <dialog class="chart-editor" node_ref=dialog aria-label=dialog_name
            on:pointerdown=move |event: web_sys::PointerEvent| {
                if event.is_primary() {
                    backdrop_pressed.set_value(event.button() == 0 && outside_dialog(event.client_x(), event.client_y()));
                }
            }
            on:pointercancel=move |_| backdrop_pressed.set_value(false)
            on:click=move |event: web_sys::MouseEvent| {
                let pressed = backdrop_pressed.get_value();
                backdrop_pressed.set_value(false);
                if event.detail() > 0 && pressed && outside_dialog(event.client_x(), event.client_y()) {
                    dismiss();
                }
            }
            on:cancel=move |ev: web_sys::Event| { ev.prevent_default(); dismiss(); }
            on:keydown=move |ev: web_sys::KeyboardEvent| {
                if ev.key() == "Enter" && ev.target().is_some_and(|el| el.dyn_ref::<web_sys::HtmlInputElement>().is_some_and(|input| matches!(input.type_().as_str(), "text" | "search"))) {
                    ev.prevent_default();
                }
                if ev.key() == "Escape" {
                    if dialog.get_untracked().is_some_and(|d| d.query_selector("[data-chosen-series][data-dragging]").ok().flatten().is_some()) { return; }
                    ev.stop_propagation();
                    ev.prevent_default();
                    dismiss();
                }
            }>
            <form on:submit=submit>
                <header class="chart-editor-heading">
                    <h2>{heading}</h2>
                    <crate::popover::CloseButton on_close=Callback::new(move |()| dismiss()) />
                </header>
                {(creating && on_add_tile.is_some()).then(|| view! {
                    <div class="chart-kinds" role="group" aria-label=t("ui.board.add_tile")>
                        <button type="button" aria-pressed=move || (!tile_mode.get()).to_string() on:click=move |_| tile_mode.set(false)>{t("ui.board.custom")}</button>
                        <button type="button" aria-pressed=move || tile_mode.get().to_string() on:click=move |_| tile_mode.set(true)>{t("ui.board.existing_tile")}</button>
                    </div>
                })}
                <label class="chart-editor-field" hidden=move || !tile_mode.get()><span>{t("ui.board.choose")}</span>
                    <select aria-label=t("ui.board.choose") on:change=move |event| {
                        let key = event_target_value(&event);
                        let defaults = on_tile_defaults.map(|callback| callback.run(key.clone())).unwrap_or_else(|| (CardDisplay::for_card(&key), false, Vec::new()));
                        tile_display.set(defaults.0);
                        tile_extrema.set(defaults.1);
                        tile_series.set(defaults.2);
                        tile_key.set(key);
                    }>
                        <option value="" prop:selected=move || !tile_available() disabled>{t("ui.board.choose")}</option>
                        {move || tile_options.get().into_iter().map(|(part, choices)| view! {
                            <optgroup label=part>{choices.into_iter().map(|(key, name)| {
                                let selected = key.clone();
                                view! { <option value=key prop:selected=move || tile_key.with(|key| key == &selected)>{name}</option> }
                            }).collect_view()}</optgroup>
                        }).collect_view()}
                    </select>
                </label>
                <label class="chart-editor-field" hidden=move || tile_mode.get()><span>{t("ui.editor.title")}</span>
                    <input type="text" node_ref=title_input prop:value=move || title.get() placeholder=move || auto_title.get() on:input=move |ev| {
                        title.set(event_target_value(&ev));
                        if !creating {
                            stop_timer();
                            timer.set_value(set_timeout_with_handle(changed, std::time::Duration::from_millis(450)).ok());
                        }
                    } on:blur=move |_| { stop_timer(); changed(); } />
                </label>
                <fieldset class="chart-editor-display" hidden=move || tile_mode.get() && !tile_available()>
                    <legend>{t("ui.editor.display")}</legend>
                    <div class="chart-editor-display-options">
                        <label><input type="radio" name="chart-display" value="values"
                            prop:checked=move || active_display() == CardDisplay::Values
                            on:change=move |_| change_display(CardDisplay::Values) />{t("ui.editor.current")}</label>
                        <label><input type="radio" name="chart-display" value="history"
                            prop:checked=move || active_display() == CardDisplay::History
                            on:change=move |_| change_display(CardDisplay::History) />{t("ui.editor.history")}</label>
                        <label hidden=move || !offers_distribution()>
                            <input type="radio" name="chart-display" value="distribution"
                                prop:checked=move || active_display() == CardDisplay::Distribution
                                on:change=move |_| change_display(CardDisplay::Distribution) />{t("ui.editor.distribution")}
                        </label>
                        <label hidden=move || !offers_extrema()>
                            <input type="checkbox" data-editor-extrema=""
                                prop:checked=move || if tile_mode.get() { tile_extrema.get() } else { daily_extrema.get() }
                                on:change=move |event| {
                                    let next = event_target_checked(&event);
                                    if tile_mode.get_untracked() { tile_extrema.set(next); } else { daily_extrema.set(next); changed(); }
                                } />{t("ui.editor.daily_extrema")}
                        </label>
                    </div>
                </fieldset>
                <label class="chart-editor-field" hidden=move || tile_mode.get() || display.get() != CardDisplay::History>
                    <span>{t("ui.editor.x_axis")}</span>
                    <select name="chart-x" on:change=move |event| {
                        let value = event_target_value(&event);
                        x.set((!value.is_empty()).then_some(value));
                        changed();
                    }>
                        <option value="" prop:selected=move || x.with(Option::is_none)>{t("ui.editor.x_time")}</option>
                        {move || {
                            let mut by_part = BTreeMap::<String, Vec<(String, String)>>::new();
                            history_options.with(|all| {
                                let labels = source_labels(all);
                                for row in all.iter().filter(|row| can_choose(row) || x.with(|current| current.as_deref() == Some(&row.key))) {
                                    by_part.entry(labels[part_key(&row.key)].clone()).or_default().push((row.key.clone(), row.name.clone()));
                                }
                            });
                            by_part.into_iter().map(|(part, choices)| view! {
                                <optgroup label=part>{choices.into_iter().map(|(key, name)| {
                                    let selected = key.clone();
                                    view! { <option value=key prop:selected=move || x.with(|current| current.as_ref() == Some(&selected))>{name}</option> }
                                }).collect_view()}</optgroup>
                            }).collect_view()
                        }}
                    </select>
                </label>
                <div class="chart-editor-panes" hidden=move || tile_mode.get() || display.get() == CardDisplay::Distribution>
                    <section class="chart-editor-pane">
                        <h3>{t("ui.editor.available")}</h3>
                        <label class="chart-editor-field"><span>{t("ui.editor.search")}</span>
                            <input type="search" node_ref=search_input on:input=move |ev| {
                                query.set(event_target_value(&ev));
                                search_toggles.update(BTreeMap::clear);
                                if let Some(list) = results.get_untracked() { list.set_scroll_top(0); }
                            } />
                        </label>
                        <div class="chart-editor-options" node_ref=results>
                            <For each=move || group_list.with(|all| all.iter().map(|g| g.id.clone()).collect::<Vec<_>>()) key=Clone::clone children=available_group />
                        </div>
                        <p class="chart-editor-empty" role="status" hidden=move || !no_results()>{t("ui.editor.no_results")}</p>
                    </section>
                    <section class="chart-editor-pane">
                        <h3>{t("ui.editor.selected")}<span class="chart-editor-count" aria-live="polite">{move || visible.with(Vec::len)}</span></h3>
                        <p class="chart-editor-empty" hidden=move || !visible.with(Vec::is_empty)>{t("ui.editor.no_selection")}</p>
                        <div class="chart-editor-selection-scroll">
                            <ol class="chart-editor-selected"><For each=move || visible.get() key=Clone::clone children=selected_row /></ol>
                        </div>
                    </section>
                </div>
                {creating.then(|| view! {
                    <footer class="chart-editor-footer">
                        {on_reset.map(|reset| view! {
                            <Show when=move || confirm_reset.get() fallback=move || view! {
                                <button type="button" node_ref=reset_button data-board-action="reset" disabled=move || !crate::view::layout().changed()
                                    on:click=move |_| show_reset(true)>{t("ui.board.reset")}</button>
                            }>
                                <div class="confirm" role="alertdialog" aria-label=t("ui.board.reset")>
                                    <p>{tf("ui.board.reset_question", &[("level", crate::view::level().name())])}</p>
                                    <button type="button" on:click=move |_| { close(); reset.run(()); }>{t("ui.board.reset_confirm")}</button>
                                    <button type="button" node_ref=keep_button on:click=move |_| show_reset(false)>{t("ui.board.cancel")}</button>
                                </div>
                            </Show>
                        })}
                        <button type="submit" class="primary" disabled=move || if tile_mode.get() { !tile_can_add() } else { visible.with(Vec::is_empty) }>{move || if tile_mode.get() || active_display() == CardDisplay::Values { t("ui.board.add_one") } else { t("ui.editor.add") }}</button>
                    </footer>
                })}
            </form>
        </dialog>
    }
}
