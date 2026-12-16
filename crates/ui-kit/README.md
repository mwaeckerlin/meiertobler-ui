# ui-kit

For developers using ui-kit in meiertobler-ui or another application.

`ui-kit` (library `ui_kit`) provides reusable browser components: styles and design tokens, header and account menu, display levels, configurable overview, charts, help popovers and value fields. meiertobler-ui uses these components. Other applications supply their own pages, cards, datapoints, help links, routes and dictionaries. The library uses Leptos for client-side rendering to WebAssembly. [FEATURES.md](https://github.com/mwaeckerlin/meiertobler-ui/blob/master/FEATURES.md), F27–F32, specifies the interface behaviour.

## Dependency

meiertobler-ui uses a workspace dependency. To use the crate from another application, add:

```toml
[dependencies]
ui-kit = { git = "https://github.com/mwaeckerlin/meiertobler-ui", package = "ui-kit" }
leptos = { version = "0.8", features = ["csr"] }
```

`Cargo.lock` records the selected Git commit. `cargo update -p ui-kit` updates that dependency. The crate version follows the meiertobler-ui workspace version.

## Stylesheet

Load `ui-kit.css` before the application stylesheet:

```html
<link rel="stylesheet" href="ui-kit.css">
<link rel="stylesheet" href="style.css">
```

The stylesheet is beside the crate's `Cargo.toml`. For a Git dependency, `cargo metadata` reports that manifest file as `manifest_path`; use its directory to locate the stylesheet:

```sh
cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "ui-kit") | .manifest_path'
```

meiertobler-ui copies `crates/ui-kit/ui-kit.css` into its served assets in the `Dockerfile`. `ui_kit::STYLE` contains the same CSS for applications that serve it programmatically. The meiertobler-ui content security policy, `style-src 'self'`, prohibits inline `<style>` blocks, so serve the CSS as a separate stylesheet from the application's origin.

The stylesheet defines palette values and semantic colour roles for light and dark themes. Component styles use the semantic roles. [DESIGN.md](https://github.com/mwaeckerlin/meiertobler-ui/blob/master/DESIGN.md) defines the visual rules. Use the available page width and the shared `--gutter` token for the horizontal margin.

Device applications share the scrolling shell, dashboard heading, `period::period_control`, `reading::reading_card` and the board. The application supplies its measurements, available dates and labels. Load the stylesheet from the same UI kit revision as the Rust dependency. Device applications supply the translations named in `DEVICE_KEYS` alongside `KEYS`.

## Setup

Initialize the translation and persistence adapters before mounting the interface:

1. Call `ui_kit::text::install(languages, translate, storage_key)` before mounting. Supply the languages in menu order and a translation function that resolves keys and substitutes `{name}` placeholders. Use a separate storage key for each application. The library selects a saved language, otherwise the first supported browser language, otherwise the first supplied language.
2. Include every `ui_kit::KEYS` entry in each language dictionary; see [Text keys](#text-keys). Translate application-owned headings, card names and status messages through the same adapter.
3. Call `ui_kit::text::install_glossary(words)` with the abbreviations the texts show, as they stand there, such as `EVU` or `Max.`. Every dictionary holds the expansion of each word under `abbr.<word>`; see [Abbreviations](#abbreviations).
4. Register the save callback with `ui_kit::view::install(save)`. It must report the actual persistence result as `Ok(())` or an error. Register the reload callback with `ui_kit::view::install_reload(load)`. After sign-in, call `ui_kit::view::loaded(stored)` with the saved view; the board and level controls wait for that value. If loading a server-stored view fails, pass a default view with the reason in `load_error`. While `load_error` is set, view changes are not saved. `SaveNote` below the header shows the reason and Try again, which calls the reload callback. After a failed save of a view already active on the page, `SaveNote` shows the reason and `retry()` saves the current view again. Call `ui_kit::view::forget()` on sign-out. The kit ignores save responses from before `forget()` or a later `loaded()` call. `local_load(key)` and `local_save(key, level, layout)` provide browser storage; `local_save` returns an error containing the text of `ui.view.browser_failed` if browser storage is unavailable or refuses the write.
5. Create `Header` with the brand, home address, navigation, current-page callback, status, user name, settings link and sign-out callback.

   An optional `brand_image` URL supplies the application logo. The header sizes it and uses the adjacent brand name as the link text.
6. Pass the cards and default order for the selected level to `Board`. Every tile has a stable key and shares one grid with all other tiles. The `rows` input preserves the ordering of layouts saved before the single grid. Set `adding` to open the tile picker. Each tile has a menu and a move handle. Supply a card for each entry in `ui_kit::view::layout().custom` with `CUSTOM_ROW` as its source. A tile’s `display` preference selects current readings or history. The optional `daily_extrema` preference controls the 24-hour minimum and maximum beside current readings.
7. Pass chart data to `LineChart`, `BarChart`, `Scatter`, `Timeline` or `StackedBarChart`. Give a `LineChart` a stable `chart` key to store its series visibility, Show separately and Show all limits choices with the user's overview.
8. Implement `HelpLinks` to resolve the `[[kind:value]]` tokens in help text. Render the text with `Help`.

## Example

This integration excerpt uses two languages and one example card. It requires application-provided adapters:

- `dictionaries::lookup` resolves every `ui_kit::KEYS` entry and its placeholders in each supported language.
- `application::save_view` stores the view under `VIEW_KEY` and invokes the callback with the actual success or error. Its storage must match the `local_load` call shown below; report success only after the write succeeds.
- `application::sign_out` performs the application's real sign-out.

The displayed card value is sample data. Replace it with application readings. The example status stays loading until the application supplies its measured status.

```rust
use leptos::prelude::*;
use ui_kit::board::{Board, Card, Row};
use ui_kit::header::{Header, NavEntry, NavLink, Status};
use ui_kit::icons::Icon;
use ui_kit::text::{Language, t};
use ui_kit::view::{Done, Layout, Level, Size, Stored};

const VIEW_KEY: &str = "vistapool-ui.view";

fn translate(code: &str, key: &str, args: &[(&str, String)]) -> String {
    dictionaries::lookup(code, key, args)
}

fn save(level: Level, layout: &Layout, done: Done) {
    application::save_view(VIEW_KEY, level, layout, done);
}

#[component]
fn App() -> impl IntoView {
    let adding = RwSignal::new(false);
    let water = Card {
        key: "water".to_owned(),
        row: "now",
        name: "Wasser".to_owned(),
        detail: "Wert".to_owned(),
        series: Vec::new(),
        x_series: None,
        size: Size::Small,
        symbol: None,
        view: ViewFn::from(|| view! { <p class="value">"27.5 °C"</p> }.into_any()),
    };
    view! {
        <Header
            brand=Signal::derive(|| "VistaPool".to_owned())
            home="/".to_owned()
            nav=Signal::derive(|| vec![NavEntry::Link(NavLink { label: "Übersicht".to_owned(), href: "/".to_owned(), icon: Icon::Overview })])
            is_current=Callback::new(|href: String| href == "/")
            status=Signal::derive(|| Status { state: "loading", text: "Status wird gelesen".to_owned(), ..Status::default() })
            user=Signal::derive(|| "pool".to_owned())
            account_links=Signal::derive(|| vec![NavLink { label: "Einstellungen".to_owned(), href: "/settings".to_owned(), icon: Icon::Settings }])
            on_logout=Callback::new(|_| application::sign_out())
        />
        <main>
            <button type="button" on:click=move |_| adding.set(true)>{move || t("ui.board.add_tile")}</button>
            <Board
                rows=Signal::derive(|| vec![Row { id: "now", title: "Jetzt".to_owned() }])
                cards=Signal::derive(move || vec![water.clone()])
                defaults=Signal::derive(|| vec!["water".to_owned()])
                adding=adding
            />
        </main>
    }
}

fn main() {
    let languages = vec![
        Language { code: "de", locale: "de-CH", name: "Deutsch" },
        Language { code: "en", locale: "en-GB", name: "English" },
    ];
    ui_kit::text::install(languages, translate, "vistapool-ui.language");
    ui_kit::view::install(save);
    let (level, layout) = ui_kit::view::local_load(VIEW_KEY).unwrap_or_default();
    ui_kit::view::loaded(Stored { on_server: false, user: "pool".to_owned(), level, layout, load_error: None });
    leptos::mount::mount_to_body(App);
}
```

The `dictionaries` and `application` modules belong to the consumer application. The save adapter calls its `Done` closure once with the actual storage result. meiertobler-ui connects the kit in `crates/frontend/src/main.rs` for texts and header, `userview.rs` for server or browser storage, and `overview.rs` for board and charts.

The board saves every tile position under `Layout.order["dashboard"]`. `dashboard_card_order` reads this sequence and resolves older row assignments. `set_dashboard_card_order` preserves known keys for hidden or temporarily unavailable tiles. Readings and charts use the same move handle for dragging and keyboard control.

## Text keys

Provide these keys in every supported language. The library passes placeholder values to the translation callback, which substitutes them into the selected text. The English column reproduces the meiertobler-ui wording as a reference.

| Key | Placeholders | English |
| --- | --- | --- |
| `ui.board.add` | | Add a card |
| `ui.board.add_one` | | Add |
| `ui.board.choose` | | Select a card |
| `ui.board.cancel` | | Cancel |
| `ui.board.custom` | | Custom tile |
| `ui.board.add_tile` | | Add tile |
| `ui.board.existing_tile` | | Readings and templates |
| `ui.board.custom_pending` | | Loading readings. |
| `ui.board.label` | | Overview cards |
| `ui.board.move_chart` | `name` | Move {name} (drag or use the arrow keys) |
| `ui.board.reset` | | Restore default |
| `ui.board.reset_confirm` | | Replace |
| `ui.board.reset_question` | `level` | Replace your layout with the default for {level}? |
| `ui.board.size_full` | | Full width |
| `ui.board.size_medium` | | Medium |
| `ui.board.size_small` | | Small |
| `ui.card.menu` | | Card menu |
| `ui.card.rename` | | Rename |
| `ui.card.configure` | | Edit |
| `ui.card.remove` | | Remove |
| `ui.chart.above` | | Above the scale: |
| `ui.chart.below` | | Below the scale: |
| `ui.chart.day` | | Day |
| `ui.chart.horizontal_axis` | | Horizontal |
| `ui.chart.legend` | | Legend |
| `ui.chart.vertical_axis` | | Vertical |
| `ui.chart.no_data` | | No values yet. |
| `ui.chart.no_reading` | | No reading |
| `ui.chart.none_selected` | | No series selected. |
| `ui.chart.options` | | Chart options |
| `ui.chart.period_totals` | | Total per series for the selected period |
| `ui.chart.select_series` | | Select data series |
| `ui.chart.series` | | Data series |
| `ui.chart.show_references` | | Show all limits |
| `ui.chart.show_single` | | Show separately |
| `ui.chart.table` | | Table |
| `ui.chart.csv` | | Download CSV |
| `ui.chart.time` | | Time |
| `ui.chart.together` | | Combined: |
| `ui.chart.together_text` | `name`, `other`, `threshold` | At least 95% of paired readings from {name} and "{other}" differ by no more than {threshold}. |
| `ui.editor.add` | | Add chart |
| `ui.editor.available` | | Available series |
| `ui.editor.current` | | Current readings |
| `ui.editor.daily_extrema` | | Daily minimum and maximum |
| `ui.editor.display` | | Display |
| `ui.editor.earlier` | `name` | Move {name} up |
| `ui.editor.history` | | History |
| `ui.editor.later` | `name` | Move {name} down |
| `ui.editor.no_results` | | No matching series. |
| `ui.editor.no_selection` | | No readings selected. |
| `ui.editor.remove` | `name` | Remove {name} |
| `ui.editor.search` | | Search series |
| `ui.editor.selected` | | Selected series |
| `ui.editor.title` | | Title |
| `ui.editor.unavailable` | | Currently unavailable |
| `ui.help.more` | | More |
| `ui.level.beginner` | | Beginner |
| `ui.level.beginner_text` | | Outdoor, heating circuit and hot water temperatures with their history, plus energy costs. |
| `ui.level.expert` | | Expert |
| `ui.level.expert_text` | | Also specialist parameters, datapoint numbers, addresses and raw values. |
| `ui.level.standard` | | Standard |
| `ui.level.standard_text` | | Overview, charts, system components, changes and errors. |
| `ui.level.switch_to` | `level` | Switch to {level} |
| `ui.level.title` | | Display |
| `ui.level.write_needs` | `level` | Editable at {level} or above. |
| `ui.nav.account` | | Account, language and display |
| `ui.nav.label` | | Main navigation |
| `ui.nav.language` | | Language |
| `ui.nav.logout` | | Sign out |
| `ui.nav.menu` | | Menu |
| `ui.popover.close` | | Close |
| `ui.popover.help_for` | `name` | Help on "{name}" |
| `ui.status.label` | `state` | State of the installation: {state} |
| `ui.status.short` | | Status |
| `ui.table.from` | | From |
| `ui.table.state` | | State |
| `ui.table.to` | | To |
| `ui.table.value` | | Value |
| `ui.view.browser_failed` | | This browser does not store the view. |
| `ui.view.load_failed` | `reason` | Your saved view could not be loaded. The page shows the default view and saves no change. Reason: {reason} |
| `ui.view.retry` | | Try again |
| `ui.view.save_failed` | `reason` | Your view is not saved. It applies until you sign out. Reason: {reason} |


## Abbreviations

Every text the kit shows, in the header, the status panel, the overview, the charts and the help, renders each installed abbreviation as `<abbr title="expansion">`; the text stays text and is never parsed as markup. A drawing of a chart has no `<abbr>`: a label with an abbreviation stands in a group `<g>` whose `<title>` follows the `<text>` and holds «EVU: Energieversorgungsunternehmen», so the text of the label keeps its own content. The expansion is the text of `abbr.<word>` in the current language and changes with it.

A word counts only as a whole word: no letter, digit or `_` touches it, so `EVU` counts in «EVU-Sperre» and not in «MEVU» or «EVUX». A word that ends in a point, such as `Max.`, needs that boundary only before it. A link token `[[kind:value]]` and an address that starts with `http://`, `https://` or `www.` stay text. Of two words that start at one place, the longer one counts.

meiertobler-ui installs every word that has a key `abbr.<word>` in its dictionaries (`i18n::abbreviations()`); a text it renders itself outside the kit calls `ui_kit::text::abbreviated(text)`.

## Public items

- `ui_kit::STYLE` contains `ui-kit.css`. `ui_kit::KEYS` lists the required translation keys.
- `text`: `Language { code, locale, name }`; `Translate = fn(code, key, args) -> String`; `install(languages, translate, storage_key)`; `languages()`; `language()` and `language_untracked()`, the current code; `locale()`, its `Intl` locale; `set_language(code)`, which also remembers the choice and sets `lang` on the document; `t(key)`; `tf(key, args)`; `install_glossary(words)`; `glossary()`, the installed abbreviations; `expansion(word)`, the text of `abbr.<word>`; `Piece::{Text, Abbr}` and `abbreviations(text, words)`, the splitting of a text at the whole words of a glossary; `abbreviated(text)`, the view of a text with each installed abbreviation as `<abbr title>`; `table_label(text)`, the original row or column name followed by visible glossary definitions on screen and in print; `abbr_title(text)`, the expansions of the abbreviations of a text as one line for an SVG `<title>`, `None` without one.
- `format`: `number(value, decimals)` and `number_plain(value, decimals)` in the current language, the second without thousands separator; `age_text(seconds)`, such as «vor 3 Minuten»; `date_time(seconds)`; `time_of_day(seconds)`; `tick(seconds, step, span)`, the label of an axis tick; `local_day(seconds)`, `YYYY-MM-DD`; `day_label(day)`; `now_seconds()`.
- `view`: `Level { Beginner, Standard, Expert }` with `ALL`, `code()`, `parse(code)` and `name()`; `Size { Small, Medium, Full }` with `ALL`, `code()` (`s`, `m`, `l`) and `name()`; `Layout`, the user's overview changes relative to the selected level's default (`version`, `order`, `size`, `hidden`, `added`, `custom`, `titles`, `chart_series`, `chart_groups`, `circuits`, `unit_names`, `series_off`, `series_on`, `single`, `references`, `known`, `visits`, `chosen`) with `changes()`, `changed()` and `reset()`; `LAYOUT_VERSION`; `Stored { on_server, user, level, layout, load_error }`; `Done = Box<dyn FnOnce(Result<(), String>)>`; `Save = fn(Level, &Layout, Done)`; `SaveState { pending, error }`; `install(save)`; `install_reload(load)`; `loaded(stored)`; `forget()`; `stored()`; `level()` and `level_untracked()`; `layout()`; `set_level(level)`; `update_layout(change)`; `commit(layout, done)`, which applies the layout after the save callback reports success; `save_state()`; `retry()`; `count_visit(until)`; `local_load(key)`; `local_save(key, level, layout) -> Result<(), String>`; components `LevelChoice { compact?, name, labelled_by?, value?, on_change? }`, the radios of the three levels with the ids `<name>-<code>`, and `SaveNote`, which `Header` shows below the header bar.
- `icons`: `Icon` provides the brand, menu, close, account, chevron and page symbols based on Lucide icons. `icon(Icon)` returns decorative inline SVG that inherits the surrounding text colour.
- `header`: `NavLink { label, href, icon }` and `NavEntry::Group { label, icon, links }` show the icon beside each label in menus. Use `NavEntry::Link(NavLink)` for a single page. `LAYOUTS` lists the values of `data-layout` in selection order. `wide` shows page links in one row and collapses groups if their links do not fit. `compact` puts the main links in «Menü». `Header` measures them on resize and content changes, then falls back to the two-row `tight` layout with an account icon. The account menu shows the full user name and `account_links` at every width. `StatusRow { state, text }` takes `ok`, `info`, `warning`, `error` or `loading`. `StatusGroup { title, rows }` and `Status { state, text, groups, commands, links }` supply the status panel. Components are `Header { brand, home, nav, is_current, status, user, account_links, on_logout }` and `LanguageChoice { name, compact?, labelled_by?, value?, on_change? }`, a labelled native select with each language written in its own language. The compact variant shows the language icon and keeps the translated field name for screen readers. `labelled_by` of `LanguageChoice` and `LevelChoice` names the heading that labels the control. `value` and `on_change` select the [draft mode](#draft-mode).
- `charts`: `Line { key, label, short, slot, points, bounds, default_off, confirmed_empty, gaps, explicit_gaps }` with `Line::new(key, label, short, slot, points)`, where `confirmed_empty` records a successful query with no valid sample and `gaps` contains the times at which the recording was interrupted. Set `explicit_gaps` when the source marks all breaks before reducing the number of points. Otherwise the chart also compares each interval with the intervals on either side; `Together { first, second, threshold }`; `unchanged(points, bounds, gaps, from, to)`, whether a series held one value through the chosen period; `pair(a, b)`; `nice_ticks(min, max, count)`; `narrow_window()`; `forget_pointers()`; `properties(values)`; `Segment { from, to, label }`; `TimelineRow { label, label_key, segments }`, one visible track for a series with recorded intervals. The chart assigns a colour to each state and shows it once in the legend; `Stack { label, slot, values, projected }`, where a projected stack keeps the colour of its `slot` with a light fill and a dashed outline; components `LineChart { title, unit, lines, note?, chart?, together?, facts?, series_open?, band?, selection_key?, range? }`, `range` the period the user chose, `BarChart { title, unit, bars, series }`, `Scatter { title, x_unit, y_unit, points, references, unit?, chart? }`, whose `chart` key keeps «Alle Grenzen zeigen» with the overview, `Timeline { title, rows, from, to, band? }` and `StackedBarChart { title, unit, labels, stacks, decimals, empty, total }`. A `slot` from 1 to 11 selects `--series-<slot>`; 0 selects the reference colour.
- `multi_chart`: `MultiUnitChart { title, chart, bands, states?, range }` draws a common time span on a separate vertical scale for each unit. `Band { key, unit, lines }` contains the measurements for one scale. Operating states share the time axis with numeric series. The chart menu opens the readings and the state intervals in one dialog.
- `Scatter` also accepts `series: Vec<ScatterSeries>` and `x_value_unit`. Pass state codes and labels in `x_categories` and in each series' `categories`. Compatible series share a vertical scale.
- `pie_chart`: `PieChart` draws the supplied `PieSlice` values in order and uses the same percentages in the diagram, legend and table. The application can supply a large first value or a calculated sum.

Each chart exposes its options at the top right. The legend displays every selected series below the plot. A pointer position or keyboard inspection updates the values for that time. The data table remains available from the menu. The board renders the title, menu and handle for each card. A chart adds its series and data table to that menu. Standalone charts render their own title and measurement controls. Keep each band's drawing key distinct and share the card's `selection_key` for its series switches.

- `board`: `Row { id, title }`; `Card { key, row, name, detail, series, x_series, size, view, symbol }`; `x_series` is the preset horizontal datapoint. `SeriesOption { key, name, part, part_number, unit, current_value, numeric, extrema, search_aliases, no_reading, inactive }`; `numeric` marks quantities and `extrema` marks sources that support minimum and maximum within the selected period. `CUSTOM_ROW` (`custom`); component `Board { rows, cards, defaults, adding, series?, value_series? }`.
- `help`: `Block::{Paragraph, List}`; `blocks(text)`; `Inline::{Text, Link { kind, value }}`; `inlines(text)`; trait `HelpLinks { link(kind, value, close) -> Option<AnyView>, text(kind, value) -> Option<String> }`, where `text` returns `None` by default for a token the application does not know, which stays as written; component `Help { name, text, links?, brief?, facts? }`.
- `popover`: component `Popover { anchor, open, on_dismiss, label, closable, top_layer?, children }`.
- `editors`: components `NumberField { id, label, draft, unit, on_edit }`, `ChoiceField { id, label, draft, options, on_edit }` and `SwitchField { id, label, checked, text, on_edit }`; `split_unit(label)`, which turns «Preis (Rp./kWh)» into the name «Preis» and the unit «Rp./kWh» and leaves every other label whole; component `FormRow { label, unit?, control?, help?, after?, field?, children }`, one line of a form (see [Forms](#forms)).
- `actions`: `Symbol::{Pencil, History}`; components `ActionButton { symbol, action, label, tip, expanded, on_click, anchor? }` and `ActionLink { symbol, action, href, label, tip }`, the small actions beside a value (see [Forms](#forms)).

A property marked `?` is optional.

## Forms

`FormRow` gives forms a shared two-column layout. The first column holds the label and its help. The second holds the control, its unit and `after`. The label column is limited to 40% of the row and `--form-label` (18rem). Each `.form-row` sets `container-type: inline-size`. The query `@container (width < 35rem)` stacks its children when the row itself is narrower than 35rem, in a page, panel or card. At 35rem, 60% of the row width minus the 1rem gap leaves 20rem for the control column. Labels and controls align across rows of the same container. Rows have no frame. A panel groups related rows where that distinction serves the form.

- `label` is the name in the current language. A name that ends in a unit in brackets shows the unit beside the control (`split_unit`), so the dictionaries keep one text per field for the label, the change log and the error messages. `unit` sets a unit where the name carries none.
- `control` is the id of the control the label names. Without it the line holds several controls with labels of their own, and the second column is a group named by the label.
- `help` receives the shared caption that keeps the superscript help button beside the last word. Pass the caption to `Help`. `after` holds what follows the control. Buttons stay on its line. A paragraph, message, list or `div` takes a line of its own in the second column. `p.note` uses the small quiet type.
- `field` becomes `data-field` of the line.

```rust
let name = Signal::derive(|| t("energy.field_price")); // «Preis (Rp./kWh)»
let help_text = Signal::derive(|| t("help.energy.field_price"));
let help = Callback::new(move |caption| view! {
    <Help name=name text=help_text caption=Some(caption) />
}.into_any());
view! {
    <FormRow label=name control="price".to_owned() field="period/1/price".to_owned() help=Some(help)>
        <input id="price" class="amount" type="text" inputmode="decimal" />
    </FormRow>
}
```

Text inputs other than `.amount` and `.time` use at most 20rem inside `.form-value`. Selects use `width: auto`, `min-width: min(100%, 20rem)` and `max-width: 100%`. They can grow for longer options and remain within their column. `input.amount` uses `--amount`; checkboxes are 1.25rem wide. Long names wrap within their label, with the help button beside them. An invalid control (`aria-invalid="true"`) has an error-coloured border; an invalid radio or checkbox has an error-coloured ring.

`ActionButton` and `ActionLink` are the small actions beside a value: a symbol in the quiet text colour with a hit area of 2rem, a visible keyboard focus, and a tip left of it that hover and keyboard focus show. `label` is the accessible name and names the action and the thing it acts on («‹Name› bearbeiten»); `tip` is the description (`aria-describedby`), short, and may add a fact such as the last change; `action` becomes `data-action`. `ActionButton` carries `aria-expanded` from `expanded`, and `anchor` is the reference a `Popover` at the button hangs at. The symbols are inline SVG; no icon font is involved.

## Draft mode

`LanguageChoice` and `LevelChoice` apply a choice at once through `set_language` and `set_level`, as the account menu and the login page use them. A page that saves the language and the level together with other settings passes `value`, the signal of its draft, and `on_change`, which receives the chosen code or level; the control then shows the draft and changes nothing in effect. The page applies its draft with `set_language` and `loaded` (or `set_level`) once its save succeeded.

```rust
let language = RwSignal::new(None::<String>);
let level = RwSignal::new(None::<Level>);
view! {
    <h2 id="page-language">{move || t("ui.nav.language")}</h2>
    <LanguageChoice
        name="language-page"
        labelled_by="page-language"
        value=Signal::derive(move || language.get().unwrap_or_else(ui_kit::text::language))
        on_change=Callback::new(move |code: String| language.set(Some(code)))
    />
    <h2 id="page-level">{move || t("ui.level.title")}</h2>
    <LevelChoice
        name="level-page"
        labelled_by="page-level"
        value=Signal::derive(move || level.get().unwrap_or_else(ui_kit::view::level))
        on_change=Callback::new(move |chosen: Level| level.set(Some(chosen)))
    />
}
```

meiertobler-ui applies the language and display level when the user makes the selection, including in Settings. Shared operating and tariff settings use a separate form.
