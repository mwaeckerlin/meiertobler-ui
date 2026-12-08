//! A modal editor for the title and ordered readings of one chart.
use crate::board::SeriesOption;
use crate::icons::{Icon, icon};
use crate::text::{abbreviated, t, tf};
use leptos::{html, prelude::*};
use std::collections::{BTreeMap, HashMap};
use wasm_bindgen::JsCast;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChartEdit {
    pub title: String,
    pub series: Vec<String>,
}

fn metadata(option: &SeriesOption) -> String {
    if option.unit.is_empty() { option.part.clone() } else { format!("{} · {}", option.part, option.unit) }
}

fn move_series(chosen: RwSignal<Vec<String>>, key: &str, direction: isize) {
    chosen.update(|keys| {
        if let Some(index) = keys.iter().position(|k| k == key)
            && let Some(next) = index.checked_add_signed(direction).filter(|&n| n < keys.len())
        {
            keys.swap(index, next);
        }
    });
}

fn focus_selected(dialog: NodeRef<html::Dialog>, key: Option<String>, action: &'static str, search: NodeRef<html::Input>) {
    request_animation_frame(move || {
        let list = dialog.get_untracked().and_then(|d| d.query_selector_all("[data-chosen-series]").ok());
        let button = list.and_then(|items| (0..items.length())
            .filter_map(|i| items.item(i)?.dyn_into::<web_sys::Element>().ok())
            .find(|el| el.get_attribute("data-chosen-series").as_ref() == key.as_ref())
            .and_then(|el| el.query_selector(&format!("button[data-series-action='{action}']:not(:disabled)")).ok().flatten()
                .or_else(|| el.query_selector("button[data-series-action='remove']:not(:disabled)").ok().flatten())));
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
    options: Vec<SeriesOption>,
    #[prop(optional)] tiles: Vec<(String, String, String)>,
    #[prop(optional)] on_add_tile: Option<Callback<String>>,
    on_save: Callback<ChartEdit>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let heading = if creating && on_add_tile.is_some() { t("ui.board.add_tile") } else if creating { t("ui.editor.add") } else { t("ui.editor.edit") };
    let dialog_name = heading.clone();
    let last = StoredValue::new(initial.clone());
    let timer = StoredValue::new_local(None::<TimeoutHandle>);
    let stop_timer = move || {
        if let Some(Some(handle)) = timer.try_get_value() { handle.clear(); }
        timer.try_set_value(None);
    };
    on_cleanup(stop_timer);
    let title = RwSignal::new(initial.title);
    let chosen = RwSignal::new(initial.series);
    let query = RwSignal::new(String::new());
    let tile_mode = RwSignal::new(false);
    let tile_key = RwSignal::new(String::new());
    let mut tile_options = BTreeMap::<String, Vec<(String, String)>>::new();
    for (part, key, name) in tiles { tile_options.entry(part).or_default().push((key, name)); }
    let terms = Memo::new(move |_| query.get().to_lowercase().split_whitespace().map(str::to_owned).collect::<Vec<_>>());
    let dialog = NodeRef::<html::Dialog>::new();
    let title_input = NodeRef::<html::Input>::new();
    let search_input = NodeRef::<html::Input>::new();
    let results = NodeRef::<html::Div>::new();
    let catalogue = StoredValue::new(options.iter().map(|o| (o.key.clone(), o.clone())).collect::<HashMap<_, _>>());
    let publish = move || {
        let series = chosen.get_untracked();
        let Some(first) = series.first() else { return };
        let entered = title.get_untracked();
        let title = if entered.trim().is_empty() {
            catalogue.with_value(|options| options.get(first).map(|o| o.name.clone()).unwrap_or_else(|| first.clone()))
        } else { entered.trim().to_owned() };
        let next = ChartEdit { title, series };
        if creating || last.with_value(|previous| *previous != next) {
            last.set_value(next.clone());
            on_save.run(next);
        }
    };
    let changed = move || { if !creating { publish(); } };
    let keywords: Vec<_> = options.iter().map(|o| format!("{} {} {} {}", o.name, o.part, o.unit, o.key).to_lowercase()).collect();
    let mut parts: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for (option, words) in options.into_iter().zip(keywords.iter().cloned()) {
        parts.entry(option.part.clone()).or_default().push((option, words));
    }
    let available = parts.into_iter().map(|(part, options)| {
        let group_words: Vec<_> = options.iter().map(|(_, words)| words.clone()).collect();
        let readings = options.into_iter().map(|(o, words)| {
            let unit = o.unit;
            let key = o.key;
            let toggle = key.clone();
            let current = key.clone();
            let fixed = key.clone();
            view! {
                <label data-option="" hidden=move || terms.with(|tokens| !tokens.iter().all(|term| words.contains(term)))>
                    <input type="checkbox" value=key disabled=move || !creating && chosen.with(|v| v.len() == 1 && v.contains(&fixed))
                        prop:checked=move || chosen.with(|keys| keys.contains(&current))
                        on:change=move |ev| {
                            let check = event_target_checked(&ev);
                            chosen.update(|keys| {
                                if check && !keys.contains(&toggle) { keys.push(toggle.clone()); }
                                if !check { keys.retain(|k| k != &toggle); }
                            });
                            changed();
                        } />
                    <span class="chart-editor-reading"><span>{abbreviated(&o.name)}</span><small>{abbreviated(&unit)}</small></span>
                </label>
            }
        }).collect_view();
        view! {
            <fieldset hidden=move || terms.with(|tokens| !group_words.iter().any(|words| tokens.iter().all(|term| words.contains(term))))>
                <legend>{abbreviated(&part)}</legend>{readings}
            </fieldset>
        }
    }).collect_view();
    let no_results = move || terms.with(|tokens| !keywords.iter().any(|text| tokens.iter().all(|term| text.contains(term))));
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
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if creating && tile_mode.get_untracked() {
            let key = tile_key.get_untracked();
            if let Some(add) = on_add_tile.filter(|_| !key.is_empty()) {
                if let Some(node) = dialog.get_untracked() { node.close(); }
                add.run(key);
            }
            return;
        }
        if creating && !chosen.with_untracked(Vec::is_empty) {
            if let Some(node) = dialog.get_untracked() { node.close(); }
            publish();
        } else { changed(); }
    };
    let selected_row = move |key: String| {
        let option = catalogue.with_value(|opts| opts.get(&key).cloned());
        let name = option.as_ref().map(|o| o.name.clone()).unwrap_or_else(|| key.clone());
        let subtitle = option.as_ref().map(metadata).unwrap_or_else(|| t("ui.editor.unavailable"));
        let label = if subtitle.is_empty() { name.clone() } else { format!("{name}, {subtitle}") };
        let previous_label = tf("ui.editor.earlier", &[("name", label.clone())]);
        let next_label = tf("ui.editor.later", &[("name", label.clone())]);
        let remove_label = tf("ui.editor.remove", &[("name", label)]);
        let row_key = StoredValue::new(key.clone());
        let at_start = move || chosen.with(|v| row_key.with_value(|k| v.first() == Some(k)));
        let at_end = move || chosen.with(|v| row_key.with_value(|k| v.last() == Some(k)));
        let shift = move |by, action| row_key.with_value(|k| {
            move_series(chosen, k, by);
            changed();
            focus_selected(dialog, Some(k.clone()), action, search_input);
        });
        let remove = move |_| {
            let next = chosen.try_update(|v| row_key.with_value(|k| {
                let i = v.iter().position(|entry| entry == k)?;
                v.remove(i);
                v.get(i).or_else(|| v.last()).cloned()
            })).flatten();
            changed();
            focus_selected(dialog, next, "remove", search_input);
        };
        view! {
            <li data-chosen-series=key>
                <span class="chart-editor-reading"><span>{abbreviated(&name)}</span><small>{abbreviated(&subtitle)}</small></span>
                <span class="chart-editor-actions">
                    <button type="button" data-series-action="earlier" disabled=at_start aria-label=previous_label.clone() title=previous_label on:click=move |_| shift(-1, "earlier")>{icon(Icon::Chevron)}</button>
                    <button type="button" data-series-action="later" disabled=at_end aria-label=next_label.clone() title=next_label on:click=move |_| shift(1, "later")>{icon(Icon::Chevron)}</button>
                    <button type="button" data-series-action="remove" disabled=move || !creating && chosen.with(|v| v.len() == 1) aria-label=remove_label.clone() title=remove_label on:click=remove>{icon(Icon::Close)}</button>
                </span>
            </li>
        }
    };
    view! {
        <dialog class="chart-editor" node_ref=dialog aria-label=dialog_name
            on:cancel=move |ev: web_sys::Event| { ev.prevent_default(); close(); }
            on:keydown=move |ev: web_sys::KeyboardEvent| {
                if ev.key() == "Enter" && ev.target().is_some_and(|el| el.dyn_ref::<web_sys::HtmlInputElement>().is_some_and(|input| matches!(input.type_().as_str(), "text" | "search"))) {
                    ev.prevent_default();
                }
                if ev.key() == "Escape" {
                    ev.stop_propagation();
                    ev.prevent_default();
                    close();
                }
            }>
            <form on:submit=submit>
                <header class="chart-editor-heading"><h2>{heading}</h2>
                    <button type="button" aria-label=t("ui.editor.close") on:click=move |_| close()>{icon(Icon::Close)}</button>
                </header>
                {(creating && on_add_tile.is_some()).then(|| view! {
                    <div class="chart-kinds" role="group" aria-label=t("ui.board.add_tile")>
                        <button type="button" aria-pressed=move || (!tile_mode.get()).to_string() on:click=move |_| tile_mode.set(false)>{t("ui.board.custom")}</button>
                        <button type="button" aria-pressed=move || tile_mode.get().to_string() on:click=move |_| tile_mode.set(true)>{t("ui.board.existing_tile")}</button>
                    </div>
                })}
                <label class="chart-editor-field" hidden=move || !tile_mode.get()><span>{t("ui.board.choose")}</span>
                    <select aria-label=t("ui.board.choose") on:change=move |event| tile_key.set(event_target_value(&event))>
                        <option value="" selected disabled>{t("ui.board.choose")}</option>
                        {tile_options.into_iter().map(|(part, choices)| view! {
                            <optgroup label=part>{choices.into_iter().map(|(key, name)| view! { <option value=key>{name}</option> }).collect_view()}</optgroup>
                        }).collect_view()}
                    </select>
                </label>
                <label class="chart-editor-field" hidden=move || tile_mode.get()><span>{t("ui.editor.title")}</span>
                    <input type="text" node_ref=title_input prop:value=move || title.get() on:input=move |ev| {
                        title.set(event_target_value(&ev));
                        if !creating {
                            stop_timer();
                            timer.set_value(set_timeout_with_handle(changed, std::time::Duration::from_millis(450)).ok());
                        }
                    } on:blur=move |_| { stop_timer(); changed(); } />
                </label>
                <div class="chart-editor-panes" hidden=move || tile_mode.get()>
                    <section class="chart-editor-pane">
                        <h3>{t("ui.editor.available")}</h3>
                        <label class="chart-editor-field"><span>{t("ui.editor.search")}</span>
                            <input type="search" node_ref=search_input on:input=move |ev| {
                                query.set(event_target_value(&ev));
                                if let Some(list) = results.get_untracked() { list.set_scroll_top(0); }
                            } />
                        </label>
                        <div class="chart-editor-options" node_ref=results>{available}</div>
                        <p class="chart-editor-empty" role="status" hidden=move || !no_results()>{t("ui.editor.no_results")}</p>
                    </section>
                    <section class="chart-editor-pane">
                        <h3>{t("ui.editor.selected")}<span class="chart-editor-count" aria-live="polite">{move || chosen.with(Vec::len)}</span></h3>
                        <p class="chart-editor-empty" hidden=move || !chosen.with(Vec::is_empty)>{t("ui.editor.no_selection")}</p>
                        <ol class="chart-editor-selected"><For each=move || chosen.get() key=Clone::clone children=selected_row /></ol>
                    </section>
                </div>
                {creating.then(|| view! {
                    <footer class="chart-editor-footer">
                        <button type="submit" class="primary" disabled=move || if tile_mode.get() { tile_key.with(String::is_empty) } else { chosen.with(Vec::is_empty) }>{move || if tile_mode.get() { t("ui.board.add_one") } else { t("ui.editor.add") }}</button>
                    </footer>
                })}
            </form>
        </dialog>
    }
}
