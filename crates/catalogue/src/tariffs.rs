//! The published 2026 household tariffs of the ten largest Swiss cities, from the data file
//! `tariffs-2026.json`, and how one of them fills a tariff period: the per-kWh prices of the
//! chosen product and of the grid and levies, the high tariff windows and whether VAT is
//! included. Fixed fees are not in the data, so a template leaves the fees of a period as they are.

use crate::energy::{Component, PERIOD_FORMAT, TariffPeriod, Window};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

/// The version of the embedded data: the day the utilities' sheets were read.
pub const DATA_VERSION: &str = "2026-12-01";

/// The first day the published tariffs of the data apply: they are the tariffs of 2026.
pub const VALID_FROM: &str = "2026-01-01";

const DATA: &str = include_str!("../tariffs-2026.json");

/// One line of a tariff sheet: a product, an option or a component, in Rp./kWh excluding VAT, or a
/// percentage of other components.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Item {
    pub name: String,
    #[serde(default)]
    pub ht: Option<f64>,
    #[serde(default)]
    pub nt: Option<f64>,
    /// A share of the components the `basis` names, in percent.
    #[serde(default)]
    pub percent: Option<f64>,
    #[serde(default)]
    pub basis: Option<String>,
    /// `dynamic` for a product whose energy price changes during the day and is published day by day.
    #[serde(default)]
    pub kind: Option<String>,
    /// Rp./kWh the product adds to its energy price, as a line of its own where it has a name.
    #[serde(default)]
    pub supplement: Option<f64>,
    #[serde(default)]
    pub supplement_name: Option<String>,
    /// Rp./kWh the product changes the price by, such as a refund, as a line of its own where it
    /// has a name, else on the Netzzuschlag.
    #[serde(default)]
    pub per_kwh_adjustment: Option<f64>,
    #[serde(default)]
    pub per_kwh_adjustment_name: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// For an option: who may take it and what it applies to.
    #[serde(default)]
    pub condition: Option<String>,
    #[serde(default)]
    pub applies_to: Option<String>,
    #[serde(default)]
    pub source: String,
    /// Whether VAT applies to this line: `Some(true)` taxable, `Some(false)` free of VAT, `None`
    /// where the sheet does not say; the user then decides.
    #[serde(default)]
    pub vat: Option<bool>,
    #[serde(default)]
    pub vat_note: Option<String>,
    /// Who may take this product, such as an annual consumption band or a dedicated meter.
    #[serde(default)]
    pub eligibility: Option<Value>,
}

/// The kind of a product whose energy price changes during the day.
pub const DYNAMIC: &str = "dynamic";

impl Item {
    /// The energy price changes during the day and is published day by day; a template leaves it
    /// for the user.
    pub fn dynamic(&self) -> bool {
        self.kind.as_deref() == Some(DYNAMIC)
    }
}

/// Where a condition text of the interface belongs: the conditions of a tariff, a product or an
/// option, the supply area of a utility, or the scope of an installation and its meter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Condition,
    Area,
    Note,
}

/// One binding of `tariff-conditions-2026.json`: the sheet by city, utility, customer group and
/// tariff type, the product or option where it names one, the field of the data it stands for and
/// the condition, whose text is `energy.condition_<condition>` in every language.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Binding {
    pub city: String,
    pub utility: String,
    pub customer_group: String,
    pub tariff_profile: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub item: Option<String>,
    pub field: String,
    pub condition: String,
}

impl Binding {
    fn of(&self, sheet: &Sheet) -> bool {
        self.city == sheet.city && self.utility == sheet.utility && self.customer_group == sheet.customer_group && self.tariff_profile == sheet.tariff_profile
    }

    /// Where its text belongs.
    pub fn scope(&self) -> Scope {
        match self.field.as_str() {
            "supplier_area" => Scope::Area,
            "note" | "notes" => Scope::Note,
            _ => Scope::Condition,
        }
    }
}

/// The caption of a tariff profile, `energy.profile_<caption>` in every language, so the products
/// of two profiles with the same names are told apart in the choice.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Caption {
    pub city: String,
    pub utility: String,
    pub customer_group: String,
    pub tariff_profile: String,
    pub caption: String,
}

/// The display caption of original component or product names of the data: the names stay the
/// identity of a line or a product, the caption explains them in the language of the interface.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct NameCaption {
    pub caption: String,
    pub names: Vec<String>,
}

/// An explanation shown beside the original names it lists, or with every tariff of a utility.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Note {
    pub note: String,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub utility: Option<String>,
}

#[derive(Deserialize)]
struct Bindings {
    bindings: Vec<Binding>,
    #[serde(default)]
    profiles: Vec<Caption>,
    #[serde(default)]
    components: Vec<NameCaption>,
    #[serde(default)]
    products: Vec<NameCaption>,
    #[serde(default)]
    notes: Vec<Note>,
    #[serde(default)]
    required: Vec<Required>,
}

/// A component of a sheet without a published price that the user must enter, such as a levy that
/// depends on the municipality. A component left without a price because another line holds it is
/// not listed.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Required {
    pub city: String,
    pub utility: String,
    pub customer_group: String,
    pub tariff_profile: String,
    pub item: String,
    pub part: Part,
}

impl Required {
    fn of(&self, sheet: &Sheet) -> bool {
        self.city == sheet.city && self.utility == sheet.utility && self.customer_group == sheet.customer_group && self.tariff_profile == sheet.tariff_profile
    }
}

/// Every component the user must enter a price for, beside the dynamic ones.
pub fn required() -> &'static [Required] {
    &texts().required
}

const CONDITIONS: &str = include_str!("../tariff-conditions-2026.json");

fn texts() -> &'static Bindings {
    static TEXTS: OnceLock<Bindings> = OnceLock::new();
    TEXTS.get_or_init(|| serde_json::from_str::<Bindings>(CONDITIONS).expect("tariff-conditions-2026.json lists the bindings"))
}

/// Every binding of a condition text to the tariff data.
pub fn bindings() -> &'static [Binding] {
    &texts().bindings
}

/// Every caption of a tariff profile.
pub fn captions() -> &'static [Caption] {
    &texts().profiles
}

fn caption_of(list: &'static [NameCaption], name: &str) -> Option<&'static str> {
    list.iter().find(|c| c.names.iter().any(|n| n == name)).map(|c| c.caption.as_str())
}

/// The caption id of an original component name of the data, `energy.component_<id>`; a name the
/// user typed or changed has none.
pub fn component_caption(name: &str) -> Option<&'static str> {
    caption_of(&texts().components, name)
}

/// The caption id of an original product name of the data, `energy.product_<id>`.
pub fn product_caption(name: &str) -> Option<&'static str> {
    caption_of(&texts().products, name)
}

/// The explanations of an original name, `energy.note_<id>` each.
pub fn name_notes(name: &str) -> Vec<&'static str> {
    texts().notes.iter().filter(|n| n.names.iter().any(|m| m == name)).map(|n| n.note.as_str()).collect()
}

/// The explanations that go with every tariff of a utility.
pub fn utility_notes(utility: &str) -> Vec<&'static str> {
    texts().notes.iter().filter(|n| n.utility.as_deref() == Some(utility)).map(|n| n.note.as_str()).collect()
}

/// The tariff of one utility for one customer group and one tariff type.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Sheet {
    pub city: String,
    pub utility: String,
    pub customer_group: String,
    pub tariff_profile: String,
    /// `dynamic` for a tariff whose energy or grid price changes during the day.
    #[serde(default)]
    pub kind: Option<String>,
    pub vat_included: bool,
    pub ht_window: String,
    #[serde(default)]
    pub window_source: Option<String>,
    /// Who may take this tariff; the interface shows the bound condition texts, never this field.
    #[serde(default)]
    pub eligibility: Option<Value>,
    /// Which part of the city this utility supplies, where several do; shown through its binding.
    #[serde(default)]
    pub supplier_area: Option<Value>,
    pub components: Vec<Item>,
    pub products: Vec<Item>,
    /// Choices beside the product that have a condition, such as a discount for a controllable
    /// installation; none is taken unless the user chooses it.
    #[serde(default)]
    pub options: Vec<Item>,
    #[serde(default)]
    pub fixed_fees_left_out: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

impl Sheet {
    /// One energy price at every time; a tariff whose grid price varies by the hour is one too, its
    /// grid price is not published in advance.
    pub fn single(&self) -> bool {
        self.ht_window == "single tariff" || self.ht_window.starts_with("not applicable")
    }

    /// The caption id of this profile.
    pub fn caption(&self) -> Option<&'static str> {
        captions()
            .iter()
            .find(|c| c.city == self.city && c.utility == self.utility && c.customer_group == self.customer_group && c.tariff_profile == self.tariff_profile)
            .map(|c| c.caption.as_str())
    }

    /// A price of this tariff changes during the day.
    pub fn dynamic(&self) -> bool {
        self.kind.as_deref() == Some(DYNAMIC)
    }

    /// The products the user chooses from.
    pub fn products(&self) -> impl Iterator<Item = &Item> {
        self.products.iter()
    }

    pub fn options(&self) -> impl Iterator<Item = &Item> {
        self.options.iter()
    }

    /// The conditions of a product of this sheet in one scope, those of the sheet first, then
    /// those of the product, each once.
    pub fn conditions(&self, product: &Item, scope: Scope) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        let sheet_level = bindings().iter().filter(|b| b.of(self) && b.item.is_none());
        let product_level = bindings().iter().filter(|b| b.of(self) && b.group.as_deref() == Some("products") && b.item.as_deref() == Some(product.name.as_str()));
        for binding in sheet_level.chain(product_level).filter(|b| b.scope() == scope) {
            if !out.contains(&binding.condition.as_str()) {
                out.push(&binding.condition);
            }
        }
        out
    }

    /// The conditions of a product of this sheet alone, for its line in the choice.
    pub fn product_conditions(&self, product: &Item) -> Vec<&'static str> {
        bindings()
            .iter()
            .filter(|b| b.of(self) && b.scope() == Scope::Condition && b.group.as_deref() == Some("products") && b.item.as_deref() == Some(product.name.as_str()))
            .map(|b| b.condition.as_str())
            .collect()
    }

    /// The conditions of an option of this sheet.
    pub fn option_conditions(&self, option: &Item) -> Vec<&'static str> {
        bindings()
            .iter()
            .filter(|b| b.of(self) && b.group.as_deref() == Some("options") && b.item.as_deref() == Some(option.name.as_str()))
            .map(|b| b.condition.as_str())
            .collect()
    }
}

/// The ten largest Swiss cities by population; a city without a sheet in the data is in preparation.
pub const CITIES: [&str; 10] = ["Zürich", "Genève", "Basel", "Lausanne", "Bern", "Winterthur", "Luzern", "St. Gallen", "Lugano", "Biel/Bienne"];

/// Every sheet of the data, in the order of the file.
pub fn sheets() -> &'static [Sheet] {
    static SHEETS: OnceLock<Vec<Sheet>> = OnceLock::new();
    SHEETS.get_or_init(|| serde_json::from_str(DATA).expect("tariffs-2026.json is a list of tariff sheets"))
}

/// One choice of the tariff select of a city: a product of one of its sheets. `qualified` adds the
/// caption of the profile, because another choice of the city reads the same without it.
#[derive(Clone, Debug)]
pub struct Choice {
    pub sheet: &'static Sheet,
    pub product: &'static Item,
    pub qualified: bool,
}

/// What a choice says without the caption of its profile: the product, one price or high and low
/// rate, a price that changes during the day, the conditions of the product.
fn plain(sheet: &Sheet, product: &Item) -> (String, bool, bool, Vec<&'static str>) {
    (product.name.clone(), sheet.single(), product.dynamic() || sheet.dynamic(), sheet.product_conditions(product))
}

/// Every product of every sheet of a city, in the order of the data; none is left out or merged.
pub fn choices(city: &str) -> Vec<Choice> {
    let all: Vec<(&'static Sheet, &'static Item)> = sheets().iter().filter(|s| s.city == city).flat_map(|s| s.products.iter().map(move |p| (s, p))).collect();
    all.iter()
        .map(|&(sheet, product)| {
            let twice = all.iter().filter(|(s, p)| plain(s, p) == plain(sheet, product)).count() > 1;
            Choice { sheet, product, qualified: twice && sheet.caption().is_some() }
        })
        .collect()
}

/// The template a tariff period was filled from: the city, the sheet by its tariff type, the
/// product and the options, the data version and the source of the product. Stored with the
/// period; a period without it was entered by hand. Only a city, without a product yet, is the
/// way chosen and nothing filled.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TemplateChoice {
    pub data: String,
    pub city: String,
    #[serde(default)]
    pub utility: String,
    #[serde(default)]
    pub tariff: String,
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub source: String,
}

impl TemplateChoice {
    /// The way of the city alone, before a product is chosen.
    pub fn city(city: &str) -> TemplateChoice {
        TemplateChoice { data: DATA_VERSION.into(), city: city.into(), ..TemplateChoice::default() }
    }

    /// The sheet and the product this choice names, where the data holds them.
    pub fn found(&self) -> Option<(&'static Sheet, &'static Item)> {
        sheets()
            .iter()
            .filter(|s| s.city == self.city && s.tariff_profile == self.tariff)
            .find_map(|s| s.products().find(|p| p.name == self.product).map(|p| (s, p)))
    }
}

/// The first web address of a source text, which may carry pages and remarks after it.
pub fn source_link(source: &str) -> Option<&str> {
    source.split_whitespace().find(|w| w.starts_with("https://") || w.starts_with("http://")).map(|w| w.trim_end_matches([';', ',', ')']))
}

fn weekday(text: &str) -> Option<u32> {
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].iter().position(|d| *d == text).map(|i| i as u32 + 1)
}

/// `Mon-Fri`, `Sat-Sun` or `Sat` as weekdays 1 Monday … 7 Sunday.
fn days(text: &str) -> Option<Vec<u32>> {
    match text.split_once('-') {
        Some((a, b)) => {
            let (a, b) = (weekday(a)?, weekday(b)?);
            (a <= b).then(|| (a..=b).collect())
        }
        None => weekday(text).map(|d| vec![d]),
    }
}

/// `HH:MM-HH:MM` as its two times.
fn times(text: &str) -> Option<(String, String)> {
    let (from, to) = text.split_once('-')?;
    let ok = |t: &str| t.len() == 5 && t.as_bytes()[2] == b':' && t.bytes().enumerate().all(|(i, b)| i == 2 || b.is_ascii_digit());
    (ok(from) && ok(to)).then(|| (from.to_owned(), to.to_owned()))
}

/// The high tariff windows of a sheet's text, such as `Mon-Fri 07:00-20:00; Sat 07:00-13:00`: each
/// time range with the weekdays before it, every day where none stand before it. `None` where the
/// text names no time.
pub fn high_windows(text: &str) -> Option<Vec<Window>> {
    let words: Vec<&str> = text.split_whitespace().map(|w| w.trim_matches(|c: char| matches!(c, ';' | ',' | ':' | '(' | ')'))).collect();
    let mut out = Vec::new();
    for (i, word) in words.iter().enumerate() {
        let Some((from, to)) = times(word) else { continue };
        let days = i.checked_sub(1).and_then(|j| days(words[j])).unwrap_or_else(|| (1..=7).collect());
        out.push(Window { days, from, to });
    }
    (!out.is_empty()).then_some(out)
}

/// A name the period stores, at most 100 characters.
fn name(text: &str) -> String {
    text.chars().take(100).collect()
}

/// Rp./kWh rounded to a ten-thousandth, so computed shares stay readable.
fn rounded(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// What applying a template did besides the prices.
#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    /// The sheet names no high tariff hours: the windows are left for the user.
    pub windows_missing: bool,
    /// The components the utility publishes no price for; they are not filled.
    pub unpublished: Vec<String>,
    /// The product's energy price changes during the day and is left for the user.
    pub energy_by_hand: bool,
}

/// The components of a sheet without a published price: no price and no share of others.
pub fn unpublished(sheet: &Sheet) -> impl Iterator<Item = &Item> {
    sheet.components.iter().filter(|c| c.ht.is_none() && c.percent.is_none())
}

/// What a price the user enters for a template is: the energy, the grid or a levy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Energy,
    Grid,
    Levy,
}

/// The prices the calculation needs that the data holds no value for, as the lines of the data they
/// belong to: the energy of a dynamic product, every grid price that changes during the day, and
/// every component without a published price that `required` lists. A template leaves them for the
/// user. A component without a price that no flag marks, such as one another line holds, is none.
pub fn by_hand<'a>(sheet: &'a Sheet, product: &'a Item) -> Vec<(Part, &'a Item)> {
    let mut out = Vec::new();
    if product.dynamic() {
        out.push((Part::Energy, product));
    }
    for component in sheet.components.iter().filter(|c| c.ht.is_none() && c.percent.is_none()) {
        let listed = required().iter().find(|r| r.of(sheet) && r.item == component.name).map(|r| r.part);
        match (component.dynamic(), listed) {
            (_, Some(part)) => out.push((part, component)),
            (true, None) => out.push((Part::Grid, component)),
            (false, None) => {}
        }
    }
    out
}

/// A line for the user to enter a price of `by_hand` on: no price yet, known by its original name.
pub fn by_hand_line(item: &Item) -> Component {
    Component { name: name(&item.name), vat: item.vat, by_hand: Some(item.name.clone()), ..Component::default() }
}

/// The line an option adds, known by the option's original name whatever the user renames it to.
fn option_line(option: &Item) -> Component {
    let ht = option.ht.unwrap_or(0.0);
    Component { name: name(&option.name), price: ht, price_low: option.nt.unwrap_or(ht), vat: option.vat, option: Some(option.name.clone()), by_hand: None }
}

/// Whether a line of a period is the line of an option, by its mark alone: a line the user entered
/// is never an option's line, whatever its name.
pub fn of_option(component: &Component, option: &str) -> bool {
    component.option.as_deref() == Some(option)
}

/// Brings a period stored before option lines carried their option to `PERIOD_FORMAT`: for each
/// option its template has chosen, the last unmarked line with the name the option gave it is
/// marked as that option's line, the way the option appended it. An option not chosen marks
/// nothing, so a line of the user's with the same name stays the user's. Prices decide nothing.
pub fn upgrade(period: &mut TariffPeriod) {
    if period.format >= PERIOD_FORMAT {
        return;
    }
    if let Some(template) = &period.template {
        for option in &template.options {
            if let Some(line) = period.components.iter_mut().rev().find(|c| c.option.is_none() && c.by_hand.is_none() && c.name == name(option)) {
                line.option = Some(option.clone());
            }
        }
    }
    period.format = PERIOD_FORMAT;
}

/// Switches an option of the template of a period on or off: on adds its line once, off removes
/// it, also after the user renamed it; every other line, the user's lines of the same name too,
/// and every other value stay as they are.
pub fn set_option(period: &mut TariffPeriod, option: &Item, on: bool) {
    upgrade(period);
    let Some(template) = period.template.as_mut() else { return };
    template.options.retain(|o| *o != option.name);
    if on {
        template.options.push(option.name.clone());
        if !period.components.iter().any(|c| of_option(c, &option.name)) {
            period.components.push(option_line(option));
        }
    } else {
        period.components.retain(|c| !of_option(c, &option.name));
    }
}

/// Fills `period` from `choice`: the energy price of the product (with its supplement), every
/// component with a price per kWh, the components that are a percentage of others computed for the
/// high and the low tariff, the product's adjustment of the Netzzuschlag, the chosen options, the
/// high tariff windows and whether VAT is included; each component keeps whether VAT applies to
/// it, or that the sheet does not say. A component without a published price is not filled; a
/// dynamic product leaves its energy price for the user. Fees, the name, the dates and the VAT
/// rate stay. `None` where the data does not hold the choice.
pub fn apply(period: &mut TariffPeriod, choice: &TemplateChoice) -> Option<Applied> {
    let (sheet, product) = choice.found()?;
    apply_sheet(period, sheet, product, &choice.options)
}

/// A period just added and filled from a template starts on the day the published tariffs apply
/// from, while it still has the date the editor proposed (`TariffPeriod::date_proposed`), later in
/// the same year, and no other period of `taken` starts from that day up to its date; a stored
/// period and every date the user chose keep their date.
pub fn start_at_validity(period: &mut TariffPeriod, taken: &[String]) {
    let date = period.valid_from.as_str();
    let same_year = date.get(..4) == VALID_FROM.get(..4);
    let free = !taken.iter().any(|other| other.as_str() >= VALID_FROM && other.as_str() <= date);
    if period.date_proposed && same_year && date > VALID_FROM && free {
        period.valid_from = VALID_FROM.to_owned();
    }
}

/// `apply` with the sheet, the product and the names of the chosen options.
pub fn apply_sheet(period: &mut TariffPeriod, sheet: &Sheet, product: &Item, chosen: &[String]) -> Option<Applied> {
    // a supplement with a name is a line of its own; without one it adds to the energy price, and
    // a product with a supplement alone takes the energy price of the first priced product
    let supplement = if product.supplement_name.is_some() { 0.0 } else { product.supplement.unwrap_or(0.0) };
    let base = sheet.products().find(|p| p.ht.is_some());
    let (ht, nt) = match (product.ht, product.nt, base) {
        (Some(ht), nt, _) => (ht + supplement, nt.unwrap_or(ht) + supplement),
        // the energy price of a dynamic product changes during the day: the user enters it
        (None, ..) if product.dynamic() => (0.0, 0.0),
        (None, _, Some(base)) if product.supplement.is_some() => (base.ht.unwrap_or(0.0) + supplement, base.nt.or(base.ht).unwrap_or(0.0) + supplement),
        (None, ..) => return None,
    };
    let mut components = Vec::new();
    if !product.dynamic() {
        components.push(Component { name: name(&product.name), price: rounded(ht), price_low: rounded(nt), vat: product.vat, ..Component::default() });
    }
    if let (Some(extra), Some(extra_name)) = (product.supplement, &product.supplement_name) {
        components.push(Component { name: name(extra_name), price: extra, price_low: extra, vat: product.vat, ..Component::default() });
    }
    // an adjustment with a name is a line of its own; without one it changes the Netzzuschlag
    let on_surcharge = product.per_kwh_adjustment.filter(|_| product.per_kwh_adjustment_name.is_none());
    let priced: Vec<&Item> = sheet.components.iter().filter(|c| c.ht.is_some()).collect();
    for item in &priced {
        let mut component = Component { name: name(&item.name), price: item.ht.unwrap_or(0.0), price_low: item.nt.or(item.ht).unwrap_or(0.0), vat: item.vat, ..Component::default() };
        if let (Some(adjustment), true) = (on_surcharge, item.name.contains("Netzzuschlag")) {
            component.price = rounded(component.price + adjustment);
            component.price_low = rounded(component.price_low + adjustment);
        }
        components.push(component);
    }
    let own_line = match (product.per_kwh_adjustment, &product.per_kwh_adjustment_name) {
        (Some(adjustment), Some(line)) => Some((adjustment, line.as_str())),
        (Some(adjustment), None) if !priced.iter().any(|c| c.name.contains("Netzzuschlag")) => Some((adjustment, product.name.as_str())),
        _ => None,
    };
    if let Some((adjustment, line)) = own_line {
        components.push(Component { name: name(line), price: adjustment, price_low: adjustment, vat: product.vat, ..Component::default() });
    }
    for item in sheet.components.iter().filter(|c| c.ht.is_none()) {
        let (Some(percent), Some(basis)) = (item.percent, item.basis.as_deref()) else { continue };
        // a component belongs to the basis where the basis names the longest word of its name
        let of_basis: Vec<&&Item> = priced.iter().filter(|c| basis.contains(key_word(&c.name))).collect();
        let sum = |price: fn(&Item) -> f64| of_basis.iter().map(|c| price(c)).sum::<f64>() * percent / 100.0;
        components.push(Component {
            name: name(&item.name),
            price: rounded(sum(|c| c.ht.unwrap_or(0.0))),
            price_low: rounded(sum(|c| c.nt.or(c.ht).unwrap_or(0.0))),
            vat: item.vat,
            ..Component::default()
        });
    }
    for option in sheet.options().filter(|o| chosen.contains(&o.name)) {
        components.push(option_line(option));
    }
    let windows = if sheet.single() { Some(Vec::new()) } else { high_windows(&sheet.ht_window) };
    // the lines are new, each option line marked
    period.components = components;
    period.format = PERIOD_FORMAT;
    period.time_of_use = !sheet.single();
    if let Some(windows) = &windows {
        period.high_windows = windows.clone();
    }
    period.vat_included = sheet.vat_included;
    period.template = Some(TemplateChoice {
        data: DATA_VERSION.into(),
        city: sheet.city.clone(),
        utility: sheet.utility.clone(),
        tariff: sheet.tariff_profile.clone(),
        product: product.name.clone(),
        options: sheet.options().filter(|o| chosen.contains(&o.name)).map(|o| o.name.clone()).collect(),
        source: source_link(&product.source).unwrap_or_default().to_owned(),
    });
    Some(Applied { windows_missing: windows.is_none(), unpublished: unpublished(sheet).map(|c| c.name.clone()).collect(), energy_by_hand: product.dynamic() })
}

/// The longest word of a name, without brackets: the word a basis text names it by.
fn key_word(name: &str) -> &str {
    name.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).max_by_key(|w| w.chars().count()).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::{EnergySettings, Fee, Interval, validate};

    fn empty_period() -> TariffPeriod {
        TariffPeriod {
            valid_from: "2026-01-01".into(),
            name: "Mein Tarif".into(),
            time_of_use: false,
            components: vec![Component { name: "x".into(), price: 1.0, price_low: 1.0, vat: Some(true), ..Component::default() }],
            high_windows: Vec::new(),
            low_dates: Vec::new(),
            fees: vec![Fee { name: "Grundpreis".into(), amount: 2.7, interval: Interval::Month }],
            vat_included: true,
            vat_percent: 8.1,
            template: None,
            format: PERIOD_FORMAT,
            date_proposed: false,
        }
    }

    fn choose(city: &str, tariff: &str, product: &str) -> TemplateChoice {
        TemplateChoice { city: city.into(), tariff: tariff.into(), product: product.into(), ..TemplateChoice::city(city) }
    }

    /// The first sheet of a city with a single price, or with high and low tariff.
    fn sheet(city: &str, single: bool) -> &'static Sheet {
        sheets().iter().find(|s| s.city == city && s.single() == single).unwrap_or_else(|| panic!("{city} single {single}"))
    }

    fn component<'a>(period: &'a TariffPeriod, name: &str) -> &'a Component {
        period.components.iter().find(|c| c.name.starts_with(name)).unwrap_or_else(|| panic!("{name} in {:?}", period.components))
    }

    #[test]
    fn a_period_filled_from_a_template_starts_when_its_tariffs_apply() {
        let proposed = "2026-12-01";
        let moved = |taken: &[&str], date: &str, untouched: bool| {
            let mut period = TariffPeriod { valid_from: date.into(), date_proposed: untouched, ..empty_period() };
            start_at_validity(&mut period, &taken.iter().map(|d| (*d).to_owned()).collect::<Vec<_>>());
            period.valid_from
        };
        assert_eq!(moved(&[], proposed, true), VALID_FROM, "a period added in December takes the 2026 prices from January on");
        assert_eq!(moved(&["2025-01-01"], proposed, true), VALID_FROM, "a period of an earlier year stays before it");
        // another period starts from that day up to its date: the date stays, so the other period keeps its time
        for other in [VALID_FROM, "2026-03-01", proposed] {
            assert_eq!(moved(&[other], proposed, true), proposed, "{other}");
        }
        assert_eq!(moved(&["2027-01-01"], proposed, true), VALID_FROM, "a later period changes nothing");
        // a stored period or a date the user chose, the same day included, and a period of another year keep their date
        for (date, untouched) in [(proposed, false), ("2026-06-01", false), ("2027-03-01", true), ("2025-07-01", true)] {
            assert_eq!(moved(&[], date, untouched), date, "{date} {untouched}");
        }
        // the mark stays in the editor and never reaches the service
        let marked = TariffPeriod { date_proposed: true, ..empty_period() };
        let sent = serde_json::to_value(&marked).unwrap();
        assert!(sent.get("date_proposed").is_none(), "{sent}");
        let back: TariffPeriod = serde_json::from_value(sent).unwrap();
        assert!(!back.date_proposed);
    }

    #[test]
    fn the_ten_largest_cities_with_prices_per_kwh_only() {
        assert_eq!(CITIES, ["Zürich", "Genève", "Basel", "Lausanne", "Bern", "Winterthur", "Luzern", "St. Gallen", "Lugano", "Biel/Bienne"]);
        assert!(sheets().iter().all(|s| CITIES.contains(&s.city.as_str())), "every sheet belongs to one of the ten cities");
        let mut seen = std::collections::BTreeSet::new();
        for sheet in sheets() {
            assert!(sheet.products().next().is_some(), "{} {} has a product", sheet.city, sheet.tariff_profile);
            assert!(!sheet.vat_included, "{}: every sheet excludes VAT", sheet.city);
            for item in sheet.components.iter().chain(&sheet.products).chain(&sheet.options) {
                assert!(item.ht.is_none_or(|p| (-5.0..50.0).contains(&p)), "{}: {} is Rp./kWh", sheet.city, item.name);
            }
            for product in sheet.products() {
                assert!(seen.insert((&sheet.city, &sheet.tariff_profile, &product.name)), "{} {} {} names one product", sheet.city, sheet.tariff_profile, product.name);
                let mut period = empty_period();
                let applied = apply(&mut period, &choose(&sheet.city, &sheet.tariff_profile, &product.name)).expect("every product applies");
                // a dynamic energy price is left for the user, never filled with an invented price
                assert_eq!(applied.energy_by_hand, product.dynamic(), "{} {}", sheet.city, product.name);
                if product.dynamic() {
                    assert!(!period.components.iter().any(|c| c.name == product.name), "{}: no energy line", product.name);
                }
                // only prices per kWh: no fee, no name, no date, no VAT rate changes
                assert_eq!(period.fees, empty_period().fees, "{}: a template leaves the fees", sheet.city);
                assert_eq!((period.name.as_str(), period.valid_from.as_str(), period.vat_percent), ("Mein Tarif", "2026-01-01", 8.1));
                assert!(!period.vat_included);
                assert_eq!(period.time_of_use, !sheet.single());
                // a component without a published price is named, never filled with 0
                for missing in &applied.unpublished {
                    assert!(!period.components.iter().any(|c| c.name == *missing), "{}: {missing} is not filled", sheet.city);
                }
                assert!(!period.components.iter().any(|c| sheet.options().any(|o| o.name == c.name)), "{}: no option is taken unless chosen", sheet.city);
                if !applied.windows_missing {
                    assert!(validate(EnergySettings { periods: vec![period.clone()], ..Default::default() }).is_ok(), "{} {}", sheet.city, product.name);
                }
                assert!(period.template.as_ref().is_some_and(|t| t.source.starts_with("https://")), "{}: {}", sheet.city, product.name);
            }
        }
    }

    #[test]
    fn winterthur_klimabronze_fills_its_prices_and_the_high_tariff_hours() {
        let double = sheet("Winterthur", false);
        let mut period = empty_period();
        // holidays are normal tariff days in Winterthur: the template adds no low tariff dates and keeps the user's
        period.low_dates = vec!["2026-12-25".into()];
        apply(&mut period, &choose("Winterthur", &double.tariff_profile, "KlimaBronze")).unwrap();
        assert_eq!(period.low_dates, vec!["2026-12-25".to_owned()]);
        let energy = &period.components[0];
        assert_eq!((energy.name.as_str(), energy.price, energy.price_low, energy.vat), ("KlimaBronze", 14.25, 13.50, Some(true)));
        assert!(period.time_of_use);
        assert_eq!(period.high_windows, vec![Window { days: vec![1, 2, 3, 4, 5], from: "07:00".into(), to: "20:00".into() }]);
        assert_eq!(component(&period, "Netznutzungsentgelt").price_low, 8.47);
        let single = sheet("Winterthur", true);
        apply(&mut period, &choose("Winterthur", &single.tariff_profile, "KlimaBronze")).unwrap();
        assert!(!period.time_of_use);
        assert_eq!(period.components[0].price, 13.87);
        assert_eq!(period.template.as_ref().map(|t| (t.city.as_str(), t.product.as_str(), t.data.as_str())), Some(("Winterthur", "KlimaBronze", DATA_VERSION)));
    }

    #[test]
    fn percentages_refunds_options_vat_and_windows_of_the_data() {
        let mut period = empty_period();
        // Genève: the cantonal levy is 13.2 % of the grid price of each tariff
        let geneva = sheet("Genève", false);
        apply(&mut period, &choose("Genève", &geneva.tariff_profile, &geneva.products().next().unwrap().name)).unwrap();
        let grid = component(&period, "Utilisation du réseau").clone();
        let cantonal = component(&period, "Redevances cantonales");
        assert_eq!((cantonal.price, cantonal.price_low), (rounded(grid.price * 0.132), rounded(grid.price_low * 0.132)), "13.2 % of the grid price");
        assert_eq!(period.high_windows.len(), 2, "weekdays and the weekend");
        // Basel: 9 % of the grid fee and the Lenkungsabgabe, which carries no VAT
        let basel = sheet("Basel", false);
        let applied = apply(&mut period, &choose("Basel", &basel.tariff_profile, &basel.products().next().unwrap().name)).unwrap();
        let (fee, steering) = (component(&period, "IWB Netznutzungsentgelt").clone(), component(&period, "Lenkungsabgabe").clone());
        let levy = component(&period, "Förderabgabe");
        assert_eq!((levy.price, levy.price_low), (rounded((fee.price + steering.price) * 0.09), rounded((fee.price_low + steering.price_low) * 0.09)));
        assert_eq!((steering.vat, levy.vat), (Some(false), Some(false)), "levies free of VAT keep that");
        assert!(applied.unpublished.is_empty());
        // Zürich: the pronatur refund is a line of its own; the discount for a controllable installation only when chosen
        let zurich = sheet("Zürich", false);
        apply(&mut period, &choose("Zürich", &zurich.tariff_profile, "ewz.pronatur")).unwrap();
        let total = |p: &TariffPeriod| (p.components.iter().map(|c| c.price).sum::<f64>(), p.components.iter().map(|c| c.price_low).sum::<f64>());
        let (high, low) = total(&period);
        assert!((high - 27.65).abs() < 1e-9 && (low - 17.30).abs() < 1e-9, "the published total of pronatur: {high} / {low}");
        assert_eq!(component(&period, "Nationale Abgaben").price, 2.30, "the Netzzuschlag as published");
        assert_eq!(period.high_windows, vec![Window { days: vec![1, 2, 3, 4, 5, 6], from: "06:00".into(), to: "22:00".into() }]);
        let option = zurich.options().next().expect("ewz has an option");
        let mut with_option = choose("Zürich", &zurich.tariff_profile, "ewz.natur");
        with_option.options = vec![option.name.clone()];
        apply(&mut period, &with_option).unwrap();
        assert_eq!(period.components.last().map(|c| (c.name.as_str(), c.price, c.price_low)), Some((option.name.as_str(), -2.0, -0.6)));
        assert_eq!(period.template.as_ref().map(|t| t.options.clone()), Some(vec![option.name.clone()]));
        // a component the utility publishes no price for is listed and not filled
        let geneva_single = sheet("Genève", true);
        let applied = apply(&mut period, &choose("Genève", &geneva_single.tariff_profile, &geneva_single.products().next().unwrap().name)).unwrap();
        assert!(applied.unpublished.iter().any(|n| n.starts_with("Swissgrid SDL")), "{:?}", applied.unpublished);
        // windows: weekdays before a time, every day where none are named
        assert_eq!(high_windows("Strompreis Tag 06:00-22:00 (no weekday restriction stated)").unwrap()[0].days, (1..=7).collect::<Vec<u32>>());
        let st_gallen = high_windows("Mon-Fri 07:00-20:00; Sat 07:00-13:00").unwrap();
        assert_eq!(st_gallen[1], Window { days: vec![6], from: "07:00".into(), to: "13:00".into() });
        assert!(high_windows("not found").is_none());
        assert!(apply(&mut period, &choose("Bern", "none", "x")).is_none());
    }

    #[test]
    fn every_condition_text_is_bound_to_a_sheet_product_or_option_of_the_data() {
        for binding in bindings() {
            let sheet = sheets().iter().find(|s| binding.of(s)).unwrap_or_else(|| panic!("{binding:?} names no sheet"));
            match (binding.group.as_deref(), binding.item.as_deref()) {
                (Some("products"), Some(name)) => assert!(sheet.products().any(|p| p.name == name), "{binding:?}"),
                (Some("options"), Some(name)) => assert!(sheet.options().any(|o| o.name == name), "{binding:?}"),
                (None, None) => {}
                other => panic!("{other:?} in {binding:?}"),
            }
        }
        let first = |city: &str, part: &str| sheets().iter().find(|s| s.city == city && s.tariff_profile.contains(part)).unwrap();
        // Luzern: the ewl area on both ewl tariffs, the CKW area on all three CKW tariffs
        let areas = |utility: &str| {
            sheets().iter().filter(|s| s.city == "Luzern" && s.utility.starts_with(utility)).map(|s| s.conditions(&s.products[0], Scope::Area)).collect::<Vec<_>>()
        };
        assert_eq!(areas("ewl"), vec![vec!["luzern_ewl_area"]; 2]);
        assert_eq!(areas("CKW"), vec![vec!["luzern_ckw_area"]; 3]);
        // Basel: the double rate below 100 A for every product, the band of each product, the heat pump scope apart
        let double = first("Basel", "Normaltarif");
        let medium = double.products().find(|p| p.name == "IWB Strom medium").unwrap();
        assert_eq!(double.conditions(medium, Scope::Condition), vec!["basel_double_rate", "basel_medium"], "sheet and product together");
        assert_eq!(double.product_conditions(medium), vec!["basel_medium"]);
        let heat_pump = first("Basel", "heat pump");
        assert_eq!(heat_pump.conditions(&heat_pump.products[0], Scope::Condition), vec!["basel_heat_pump"]);
        assert_eq!(heat_pump.conditions(&heat_pump.products[0], Scope::Note), vec!["basel_heat_pump_note"], "the interruption terms stand apart");
        // St. Gallen U, CKW ES, and the ewz option
        let u = first("St. Gallen", "interruptible");
        assert_eq!(u.conditions(&u.products[0], Scope::Condition), vec!["stgallen_interruptible"]);
        let es = first("Luzern", "interruptible");
        assert_eq!(es.conditions(&es.products[0], Scope::Condition), vec!["luzern_interruptible"]);
        let zurich = &sheets()[0];
        assert_eq!(zurich.option_conditions(zurich.options().next().unwrap()), vec!["zurich_control_option"]);
        // Genève: the heat pump condition on each PAC product, its scope note on the first
        let geneva = first("Genève", "HP/HD");
        let pac = geneva.products().find(|p| p.name.starts_with("Tarif pompe")).unwrap();
        assert_eq!((geneva.conditions(pac, Scope::Condition), geneva.conditions(pac, Scope::Note)), (vec!["geneva_heat_pump"], vec!["geneva_heat_pump_note"]));
        // Winterthur: the Doppeltarif comes first and has no condition; every Einfachtarif product
        // names the meter without tariff times (Tarifordnung Art. 3 Abs. 2)
        let winterthur = choices("Winterthur");
        assert!(!winterthur[0].sheet.single(), "the Doppeltarif first");
        for choice in &winterthur {
            let expected: Vec<&str> = if choice.sheet.single() { vec!["winterthur_single_meter"] } else { Vec::new() };
            assert_eq!(choice.sheet.product_conditions(choice.product), expected, "{}", choice.product.name);
        }
    }

    #[test]
    fn only_a_price_the_data_marks_as_required_is_left_for_the_user() {
        // every marked component exists in exactly one sheet and has no published price
        for row in required() {
            let sheets: Vec<&Sheet> = sheets().iter().filter(|s| row.of(s)).collect();
            assert_eq!(sheets.len(), 1, "{row:?}");
            assert!(unpublished(sheets[0]).any(|c| c.name == row.item), "{row:?}");
        }
        // what the user enters, per sheet: dynamic prices, and the marked levies
        let parts = |city: &str, utility: &str| -> Vec<Vec<Part>> {
            sheets().iter().filter(|s| s.city == city && s.utility.starts_with(utility)).map(|s| by_hand(s, &s.products[0]).into_iter().map(|(p, _)| p).collect()).collect()
        };
        assert_eq!(parts("Luzern", "CKW"), vec![vec![Part::Levy], vec![Part::Levy], vec![Part::Grid, Part::Levy]]);
        assert_eq!(parts("Luzern", "ewl"), vec![Vec::<Part>::new(); 2]);
        assert_eq!(parts("Genève", "SIG"), vec![Vec::<Part>::new(); 2], "the SIG system services are part of another line");
        let ail = sheets().iter().find(|s| s.city == "Lugano" && s.dynamic()).unwrap();
        let dynamic = ail.products().find(|p| p.dynamic()).unwrap();
        assert_eq!(by_hand(ail, dynamic).into_iter().map(|(p, _)| p).collect::<Vec<_>>(), vec![Part::Energy, Part::Grid]);
    }

    #[test]
    fn an_option_line_keeps_its_option_whatever_the_user_names_it() {
        let zurich = &sheets()[0];
        let (option, product) = (zurich.options().next().unwrap(), &zurich.products[0]);
        let mut period = empty_period();
        apply_sheet(&mut period, zurich, product, &[]).unwrap();
        let without = period.components.len();
        let lines = |p: &TariffPeriod| p.components.iter().filter(|c| of_option(c, &option.name)).count();
        set_option(&mut period, option, true);
        assert_eq!((period.components.len(), lines(&period)), (without + 1, 1));
        period.components.last_mut().unwrap().name = "Rabatt Leistungsbegrenzung".into();
        // off removes the renamed line; on adds it once under the option's name
        set_option(&mut period, option, false);
        assert_eq!(period.components.len(), without);
        assert!(!period.components.iter().any(|c| c.name == "Rabatt Leistungsbegrenzung"));
        set_option(&mut period, option, true);
        set_option(&mut period, option, true);
        assert_eq!((period.components.len(), lines(&period)), (without + 1, 1), "no second line");
        // a renamed line keeps its name through storing and reading, and the option still finds it
        period.components.last_mut().unwrap().name = "Rabatt".into();
        let mut period: TariffPeriod = serde_json::from_str(&serde_json::to_string(&period).unwrap()).unwrap();
        set_option(&mut period, option, true);
        assert_eq!(period.components.iter().filter(|c| c.name == "Rabatt").count(), 1, "the user's name stays");
        set_option(&mut period, option, false);
        assert_eq!((period.components.len(), lines(&period)), (without, 0));
        assert_eq!(period.template.as_ref().map(|t| t.options.len()), Some(0));
        // a period stored before lines carried their option: the line of a chosen option is found
        // once by the name the option gave it, when the period is stored again or switched
        set_option(&mut period, option, true);
        let mut legacy: TariffPeriod = serde_json::from_str(&serde_json::to_string(&period).unwrap().replace(&format!(",\"option\":{}", serde_json::to_string(&option.name).unwrap()), "").replace(",\"format\":2", "")).unwrap();
        assert_eq!((legacy.format, lines(&legacy)), (0, 0), "stored by an earlier version");
        let mut stored = legacy.clone();
        upgrade(&mut stored);
        assert_eq!((stored.format, lines(&stored)), (PERIOD_FORMAT, 1));
        set_option(&mut legacy, option, false);
        assert_eq!((legacy.components.len(), legacy.format), (without, PERIOD_FORMAT));
        // a template applied with the option chosen marks its line too
        let mut chosen = empty_period();
        apply_sheet(&mut chosen, zurich, product, std::slice::from_ref(&option.name)).unwrap();
        assert_eq!(lines(&chosen), 1);
        assert!(chosen.components.iter().any(|c| c.option.as_deref() == Some(option.name.as_str())));
    }

    #[test]
    fn a_line_of_the_user_with_the_name_of_an_option_stays_the_user_s() {
        let zurich = &sheets()[0];
        let (option, product) = (zurich.options().next().unwrap(), &zurich.products[0]);
        let own = Component { name: name(&option.name), price: 5.0, price_low: 5.0, ..Component::default() };
        let options = |p: &TariffPeriod| p.components.iter().filter(|c| of_option(c, &option.name)).count();
        let owns = |p: &TariffPeriod| p.components.iter().filter(|c| **c == own).count();
        // alone: on adds the option's discount beside it, off removes the discount only
        let mut period = empty_period();
        apply_sheet(&mut period, zurich, product, &[]).unwrap();
        period.components.push(own.clone());
        set_option(&mut period, option, true);
        assert_eq!((options(&period), owns(&period)), (1, 1), "{:?}", period.components);
        set_option(&mut period, option, false);
        assert_eq!((options(&period), owns(&period)), (0, 1));
        set_option(&mut period, option, false);
        assert_eq!(owns(&period), 1, "off with no option line deletes nothing of the user's");
        // beside the marked option line: each switch touches the option's line exactly once
        set_option(&mut period, option, true);
        set_option(&mut period, option, true);
        assert_eq!((options(&period), owns(&period)), (1, 1));
        set_option(&mut period, option, false);
        assert_eq!((options(&period), owns(&period)), (0, 1));
        // through storing and reading the user's line keeps its name, price and identity
        let mut period: TariffPeriod = serde_json::from_str(&serde_json::to_string(&period).unwrap()).unwrap();
        set_option(&mut period, option, true);
        assert_eq!((options(&period), owns(&period)), (1, 1));
        // a period stored before, whose option was not chosen: the line of the same name is the user's
        let mut legacy = empty_period();
        apply_sheet(&mut legacy, zurich, product, &[]).unwrap();
        legacy.components.push(own.clone());
        legacy.format = 0;
        upgrade(&mut legacy);
        assert_eq!((options(&legacy), owns(&legacy)), (0, 1));
        set_option(&mut legacy, option, true);
        assert_eq!((options(&legacy), owns(&legacy)), (1, 1));
        // a period stored before whose chosen option line the user renamed: marked when it is
        // read for editing finds no line, and a line the user adds afterwards stays the user's
        let mut renamed = empty_period();
        apply_sheet(&mut renamed, zurich, product, std::slice::from_ref(&option.name)).unwrap();
        for line in &mut renamed.components {
            if line.option.is_some() {
                line.option = None;
                line.name = "Rabatt".into();
            }
        }
        renamed.format = 0;
        upgrade(&mut renamed);
        assert_eq!((renamed.format, options(&renamed)), (PERIOD_FORMAT, 0));
        renamed.components.push(own.clone());
        set_option(&mut renamed, option, false);
        assert_eq!(owns(&renamed), 1, "the user's line stays");
        assert!(renamed.components.iter().any(|c| c.name == "Rabatt"), "a line nobody can tell apart from the user's stays too");
    }

    #[test]
    fn every_choice_reads_apart_and_every_original_name_keeps_its_identity() {
        let mut qualified = Vec::new();
        for city in CITIES {
            let choices = choices(city);
            let products: usize = sheets().iter().filter(|s| s.city == city).map(|s| s.products.len()).sum();
            assert_eq!(choices.len(), products, "{city}: every product stays a choice");
            let labels: Vec<_> = choices.iter().map(|c| (plain(c.sheet, c.product), c.qualified.then(|| c.sheet.caption()).flatten())).collect();
            for (i, label) in labels.iter().enumerate() {
                assert!(!labels[i + 1..].contains(label), "{city}: {label:?} twice");
            }
            qualified.extend(choices.iter().filter(|c| c.qualified).filter_map(|c| c.sheet.caption()));
        }
        // CKW Netz E against ES, St. Gallen K against U: every profile caption tells two choices apart
        assert_eq!(captions().len(), 5, "K with high and low rate and K single share one caption");
        for caption in captions() {
            assert!(qualified.contains(&caption.caption.as_str()), "{caption:?}");
        }
        // the captions and notes name original names of the data, a name one caption at most
        let mut names: Vec<&str> = Vec::new();
        for sheet in sheets() {
            for item in sheet.components.iter().chain(&sheet.products).chain(&sheet.options) {
                names.push(&item.name);
                names.extend(item.supplement_name.as_deref());
                names.extend(item.per_kwh_adjustment_name.as_deref());
            }
        }
        for list in [&texts().components, &texts().products] {
            for caption in list.iter() {
                for name in &caption.names {
                    assert!(names.contains(&name.as_str()), "{name} is no name of the data");
                    assert!(name.chars().count() <= 100, "{name}: a line keeps 100 characters of its name, the caption must still find it");
                    assert_eq!(list.iter().filter(|c| c.names.contains(name)).count(), 1, "{name}");
                }
            }
        }
        for note in &texts().notes {
            assert!(note.names.iter().all(|n| names.contains(&n.as_str())), "{note:?}");
            assert!(note.utility.as_ref().is_none_or(|u| sheets().iter().any(|s| s.utility == *u)), "{note:?}");
        }
        assert_eq!(component_caption("Netzzuschlag"), Some("federal_grid_surcharge"));
        assert_eq!(component_caption("Netzzuschlag "), None, "a name the user changed is no original name");
        assert_eq!(name_notes("Öffentliche Leistungen BS (0.85) und Konzessionsgebühr (0.65)"), vec!["basel_public_concession_breakdown"]);
        let ail = sheets().iter().find(|s| s.city == "Lugano").unwrap();
        assert_eq!(utility_notes(&ail.utility), vec!["ail_product_family"]);
        for sheet in sheets().iter().filter(|s| s.utility == ail.utility) {
            assert!(sheet.products().all(|p| name_notes(&p.name).contains(&"ail_product_family")), "PMI explained with every AIL product line: {}", sheet.tariff_profile);
        }
        // a product with a caption keeps its original name as the stored identity of the choice
        let geneva = choices("Genève").into_iter().find(|c| product_caption(&c.product.name) == Some("geneva_heat_pump_20")).unwrap();
        let mut period = empty_period();
        apply(&mut period, &choose("Genève", &geneva.sheet.tariff_profile, &geneva.product.name)).unwrap();
        assert_eq!(period.template.as_ref().map(|t| t.product.as_str()), Some("Tarif PAC, 20% Vitale Vert"));
        assert!(period.components.iter().any(|c| c.name == "Tarif PAC, 20% Vitale Vert"), "the energy line keeps the original name");
    }

    #[test]
    fn unknown_vat_stays_unknown_and_a_dynamic_product_leaves_the_energy_price() {
        // every line keeps the VAT the sheet states, `None` where it does not say
        for sheet in sheets() {
            for product in sheet.products().filter(|p| p.ht.is_some()) {
                let mut period = empty_period();
                apply(&mut period, &choose(&sheet.city, &sheet.tariff_profile, &product.name)).unwrap();
                for item in sheet.components.iter().filter(|c| c.ht.is_some()) {
                    let line = component(&period, &item.name.chars().take(100).collect::<String>());
                    assert_eq!(line.vat, item.vat, "{}: {}", sheet.city, item.name);
                }
            }
        }
        // a dynamic product fills the grid and the levies and leaves the energy price for the user
        let mut dynamic = sheet("Lugano", false).clone();
        dynamic.products = vec![Item { name: "Casa & PMI dinamica".into(), kind: Some(DYNAMIC.into()), ht: None, nt: None, ..dynamic.products[0].clone() }];
        let product = dynamic.products[0].clone();
        assert!(product.dynamic());
        let mut period = empty_period();
        let filled = sheet("Lugano", false).components.iter().filter(|c| c.ht.is_some()).count();
        let applied = apply_sheet(&mut period, &dynamic, &product, &[]).unwrap();
        assert!(applied.energy_by_hand);
        assert_eq!(period.components.len(), filled, "no energy line, no invented price");
        assert!(!period.components.iter().any(|c| c.name == product.name));
        // AIL dynamic: grid and energy both change during the day; neither is filled, the grid is named as not published
        let ail = sheets().iter().find(|s| s.city == "Lugano" && s.dynamic()).expect("the AIL dynamic tariff");
        for product in ail.products() {
            let mut period = empty_period();
            let applied = apply(&mut period, &choose("Lugano", &ail.tariff_profile, &product.name)).unwrap();
            assert!(applied.energy_by_hand && applied.unpublished.iter().any(|n| n.starts_with("Tariffa trasporto")), "{applied:?}");
            assert!(!period.components.iter().any(|c| c.name.starts_with("Tariffa trasporto") || c.name == product.name), "{:?}", period.components);
        }
    }
}
