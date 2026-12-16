use catalogue::{Catalogue, graphs::Series};
pub use ui_kit::labels::label;

pub fn install() {
    ui_kit::labels::install(|key| {
        let series = Series::parse(key)?;
        Catalogue::embedded().find(series.unit, series.id).map(crate::format::datapoint_name)
    });
}
