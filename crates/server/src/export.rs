//! The export of the stored data: the user chooses among four areas (current readings, time
//! series, log, user configuration). The answer is one JSON file for every choice. Only the time
//! series with the additional CSV files make several files, and so a ZIP archive.
//!
//! The exporter reads tables in batches by primary key within one database snapshot. The system
//! page reports progress and offers the completed file for download. The direct API streams
//! the same output as it is written and breaks the response if generation fails.
//!
//! `TABLES` explicitly classifies every database column as exported, internal or excluded.
//! The schema test requires a decision for each column.

use crate::app::{AppState, ErrorBody, IDENTITY_PATH, VERSIONS_PATH, discover_for_export, in_session, session};
use crate::device::{Device, DeviceError};
use crate::error::ApiError;
use crate::metrics::{DeviceView, Observation};
use crate::operating::Operating;
use crate::recorder::{ACTOR_JSON, Dialect, SettingItem, Store, decode_actor, hide_layouts, unix_now, user_key};
use crate::session::Active;
use axum::Json as Answer;
use axum::body::{Body, Bytes};
use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use catalogue::graphs::{Series, recorded_series};
use catalogue::{Catalogue, Reading, Unit, interpret};
use futures_util::TryStreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Digest;
use sqlx::{AnyConnection, AssertSqlSafe, Row};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write as _};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};

pub mod jobs;

/// Rows read from the database and written to the output in one step.
pub const BATCH_ROWS: usize = 5000;

/// Exports that run at once; device capture precedes the database snapshot.
pub const MAX_RUNNING: usize = 1;

/// Chunks of the output that wait for a slow download before the reading of the database waits too.
const CHANNEL_CHUNKS: usize = 4;

/// The byte budget of the output buffer: the bytes collected before they go to the download. A
/// record is written whole, so the buffer holds at most this budget and one record.
pub const FLUSH_BYTES: usize = 1 << 20;

/// The most bytes the output buffer has held at one time since the last reset; a measurement for the tests.
pub static PEAK_PENDING: AtomicUsize = AtomicUsize::new(0);

/// The name the format carries in the JSON file, and its version.
pub const FORMAT: &str = "meiertobler-ui-export";
pub const FORMAT_VERSION: u32 = 4;

/// CSV field separator. Numeric values use a decimal point.
const CSV_SEPARATOR: u8 = b';';
const CSV_BOM: &[u8] = b"\xEF\xBB\xBF";

/// The first characters of a text that a spreadsheet reads as a formula.
const FORMULA_START: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];

/// An audit entry of another user whose items cannot be projected safely: one secret item stands
/// for all of them.
const UNREADABLE_ITEMS: &str = "[{\"part\":\"unknown\",\"setting\":\"unreadable\",\"old\":null,\"new\":null,\"secret\":true}]";
const DEVICE_RAW_POLICY: &str = "raw preserves JSON answers with credential fields redacted; raw_text is the same redacted JSON serialized as text. Non-JSON response text and unstructured error bodies are omitted.";

/// The four areas the user chooses among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Current,
    Series,
    Log,
    Config,
}

impl Area {
    pub const ALL: [Area; 4] = [Area::Current, Area::Series, Area::Log, Area::Config];

    pub fn code(self) -> &'static str {
        match self {
            Area::Current => "current",
            Area::Series => "series",
            Area::Log => "log",
            Area::Config => "config",
        }
    }

    fn parse(code: &str) -> Option<Area> {
        Area::ALL.into_iter().find(|a| a.code() == code)
    }

    fn note(self) -> &'static str {
        match self {
            Area::Current => "Fresh system identity/version documents and sequential reads of every readable catalogue point of the controller and discovered enabled parts, with raw answers, interpreted readings, individual request/response times and failures. These are not simultaneous measurements. Discovery preserves labels, enablement and configuration errors. recorder_snapshot separately retains the earlier in-memory recorder round and its original times.",
            Area::Series => "All retained time series rows: recorded readings, 15-minute aggregates, estimated energy, recording timing periods and recording counters. Stored rows are exported without thinning or interpolation.",
            Area::Log => "Change events in change_log and observation intervals in settings_history are exported separately, with the same privacy rules as the change log in the interface.",
            Area::Config => "Saved local settings, effective operating settings and their sources, energy settings with all tariff periods, the requesting user's saved display level and overview layout, and browser preferences when supplied.",
        }
    }
}

/// What the user chose: the areas and whether the time series also come as CSV files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub current: bool,
    pub series: bool,
    pub log: bool,
    pub config: bool,
    pub csv: bool,
}

impl Selection {
    pub fn has(&self, area: Area) -> bool {
        match area {
            Area::Current => self.current,
            Area::Series => self.series,
            Area::Log => self.log,
            Area::Config => self.config,
        }
    }

    /// The parameters `areas=current,series,log,config` and `csv=1`. An empty choice, an unknown
    /// area and CSV without time series are refused with a code of their own.
    pub fn parse(areas: Option<&str>, csv: Option<&str>) -> Result<Selection, ApiError> {
        let mut selection = Selection::default();
        for code in areas.unwrap_or_default().split(',').map(str::trim).filter(|c| !c.is_empty()) {
            match Area::parse(code) {
                Some(Area::Current) => selection.current = true,
                Some(Area::Series) => selection.series = true,
                Some(Area::Log) => selection.log = true,
                Some(Area::Config) => selection.config = true,
                None => {
                    return Err(ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "export_unknown_area",
                        format!("«{code}» is none of the areas current, series, log and config"),
                        json!({ "detail": code }),
                    ));
                }
            }
        }
        selection.csv = match csv.map(str::trim) {
            None | Some("") | Some("0") | Some("false") => false,
            Some("1") | Some("true") => true,
            Some(other) => return Err(ApiError::bad_request(format!("csv is 0 or 1, not «{other}»"))),
        };
        if !(selection.current || selection.series || selection.log || selection.config) {
            return Err(ApiError::new(StatusCode::BAD_REQUEST, "export_empty_selection", "no area is selected; name at least one of current, series, log and config", json!({})));
        }
        if selection.csv && !selection.series {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "export_csv_needs_series",
                "CSV files exist only for the time series; select the area series or leave csv out",
                json!({}),
            ));
        }
        Ok(selection)
    }

    /// Without a history database only the areas that need none are served: the current readings
    /// read directly from the device, and the effective operating
    /// settings of the configuration. Returns what is served and the areas that are refused; an
    /// error when nothing is left.
    pub fn without_database(&self) -> Result<(Selection, Vec<&'static str>), ApiError> {
        let refused: Vec<&'static str> = [(self.series, Area::Series), (self.log, Area::Log)].into_iter().filter(|(chosen, _)| *chosen).map(|(_, area)| area.code()).collect();
        if !(self.current || self.config) {
            return Err(no_database());
        }
        Ok((Selection { series: false, log: false, csv: false, ..*self }, refused))
    }

    /// Whether the export reads the database: the time series, the log and the stored part of the
    /// configuration do. The current readings open no database connection.
    pub fn reads_database(&self) -> bool {
        self.series || self.log || self.config
    }

    /// Several files, so a ZIP archive: only the time series with their CSV files.
    pub fn zip(&self) -> bool {
        self.series && self.csv
    }

    fn codes(&self) -> Vec<&'static str> {
        Area::ALL.into_iter().filter(|a| self.has(*a)).map(Area::code).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Int,
    Float,
    /// Seconds since 1970-01-01 UTC; the output adds a column with the ISO 8601 time.
    Time,
    /// Text that holds JSON; the JSON file carries the value, the CSV file the text.
    Json,
    /// A user name or identity stored as a JSON string; the export carries the decoded text.
    Name,
}

impl Kind {
    fn code(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Int => "integer",
            Kind::Float => "decimal",
            Kind::Time => "time",
            Kind::Json => "json",
            Kind::Name => "text",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The column is in the export.
    Export,
    /// The export reads the column to page or decode, and does not write it.
    Helper,
    /// The column never leaves; the note names why.
    Exclude,
}

#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub name: &'static str,
    pub kind: Kind,
    pub decision: Decision,
    /// What the column holds, with its unit; for an excluded column the reason.
    pub note: &'static str,
}

const fn col(name: &'static str, kind: Kind, decision: Decision, note: &'static str) -> Column {
    Column { name, kind, decision, note }
}

/// How the values of a table came about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataKind {
    /// A reading of the device, as the recorder stored it.
    Measured,
    /// Values computed from measurements over an interval.
    Aggregated,
    /// Energy that the service estimates from the recorded power; nothing was metered.
    Estimated,
    /// Settings and their stored documents.
    Configuration,
    /// Changes of settings, in the order they happened.
    Log,
    /// Counters and timings of the recording.
    Metadata,
}

impl DataKind {
    pub fn code(self) -> &'static str {
        match self {
            DataKind::Measured => "measured",
            DataKind::Aggregated => "aggregated",
            DataKind::Estimated => "estimated",
            DataKind::Configuration => "configuration",
            DataKind::Log => "log",
            DataKind::Metadata => "metadata",
        }
    }
}

/// Which retention setting deletes rows of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retention {
    Raw,
    Aggregate,
    Changes,
    /// No retention setting applies: the rows stay.
    Always,
}

impl Retention {
    fn rule(self) -> &'static str {
        match self {
            Retention::Raw => "RECORDER_RAW_RETENTION",
            Retention::Aggregate => "RECORDER_AGGREGATE_RETENTION",
            Retention::Changes => "CHANGES_RETENTION",
            Retention::Always => "none",
        }
    }

    /// The limit in seconds; `None` keeps the rows without limit.
    fn seconds(self, operating: &Operating) -> Option<u64> {
        let limit = match self {
            Retention::Raw => operating.raw_retention,
            Retention::Aggregate => operating.aggregate_retention,
            Retention::Changes => operating.changes_retention,
            Retention::Always => None,
        };
        limit.map(|d| d.as_secs())
    }
}

#[derive(Debug)]
pub struct Table {
    pub name: &'static str,
    pub kind: DataKind,
    pub note: &'static str,
    /// The area that exports the table; `None`: the table is excluded completely.
    pub area: Option<Area>,
    /// The primary key, in the order of the keyset pagination.
    pub key: &'static [&'static str],
    /// The columns of the earliest and the latest time of a row, where the table has times.
    pub earliest: Option<&'static str>,
    pub latest: Option<&'static str>,
    pub retention: Retention,
    /// A column that must equal the key of the requesting user: the table holds one row per user and
    /// each user exports his own.
    pub own_rows: Option<&'static str>,
    pub columns: &'static [Column],
}

use Decision::{Exclude, Export, Helper};
use Kind::{Float, Int, Json, Name, Text, Time};

static HISTORY_RAW: [Column; 3] = [
    col("series", Text, Export, "Series key: the part and the datapoint number, for example controller/1115. The series dictionary names every series."),
    col("t", Time, Export, "Time of the stored sample. Its validity depends on the recorder_timing periods and the next observation; a gap can end validity before the next stored sample."),
    col("v", Float, Export, "Numeric value as stored by the recorder; the export applies no catalogue scaling. Null records an unavailable value. The stored row does not distinguish a missing sensor value from a failed or invalid read."),
];

static HISTORY_AGGREGATE: [Column; 7] = [
    col("series", Text, Export, "Series key, as in history_raw."),
    col("bucket", Time, Export, "Start of the 15-minute bucket."),
    col("vmin", Float, Export, "Lowest value in the bucket, in the unit of the datapoint."),
    col("vavg", Float, Export, "Time-weighted average of the bucket, in the unit of the datapoint."),
    col("vmax", Float, Export, "Highest value in the bucket, in the unit of the datapoint."),
    col("n", Int, Export, "Number of stored non-null samples in this bucket. Zero can mean a held earlier value or no usable value; inspect vmin, vavg and vmax."),
    col("coverage_runs", Json, Export, "Continuously covered parts of this quarter-hour. Each part gives start (inclusive) and end (exclusive) in Unix seconds, its min, time-weighted avg and max in the series unit. An empty array with a numeric bucket average means the full quarter was covered; with a null average it means no usable value. Null means this older aggregate has no recorded coverage detail."),
];

static HISTORY_META: [Column; 2] = [
    col("name", Text, Export, "aggregated_until, energy_until and energy_pause_until track the progress of measurement aggregation, energy calculation and compressor pause analysis. energy_calculation and schema_version identify the calculation and database schema versions."),
    col("amount", Int, Export, "Unix time in seconds for the three progress counters, or the version number."),
];

static SETTINGS_HISTORY: [Column; 5] = [
    col("unit", Text, Export, "Part of the installation: controller, or <subsystem>/<instance>."),
    col("datapoint", Int, Export, "Datapoint number of the setting."),
    col("since", Time, Export, "First read with this value."),
    col("seen", Time, Export, "Last observation with this value. A subsequent change is detected at the first observation with a different value."),
    col("reading", Json, Export, "The value of the setting, as read."),
];

static CHANGE_LOG: [Column; 15] = [
    col("change_id", Text, Export, "Key of the entry: the microseconds of its insertion, then random digits."),
    col("unit", Text, Export, "Part of the installation, or service, energy or settings for a setting of this service."),
    col("datapoint", Int, Export, "Datapoint number; 0 for a setting of this service."),
    col("setting", Text, Export, "Name of the setting of this service, where the entry names one."),
    col("changed_after", Time, Export, "For a change seen by the recorder: the last read with the old value."),
    col("changed_at", Time, Export, "Time of the change; for a change seen by the recorder, of the first read with the new value."),
    col("old_reading", Json, Export, "Value before the change."),
    col("new_reading", Json, Export, "Value after the change."),
    col("origin", Text, Export, "tool: written through this interface; outside: seen by the recorder (another application, the panel of the device, or the device)."),
    col("username", Name, Export, "User of a change through this interface; empty for a change seen by the recorder."),
    col("outcome", Text, Export, "Read-back after a write: confirmed, differs or readback_failed."),
    col("requested_reading", Json, Export, "The value sent, where the read-back did not confirm it."),
    col("username_encoding", Text, Helper, "Storage format of username; the export carries the decoded name."),
    col("actor_identity", Name, Export, "How the user signed in: device:<SmartGuard user> or oidc:<subject of the identity provider>."),
    col("items", Json, Export, "Settings changed by one save, with old and new values. For another or unknown user, overview layouts and items that cannot be safely projected are replaced by redacted markers. Secret items contain no values."),
];

static OPERATING_SETTINGS: [Column; 4] = [
    col("name", Text, Export, "Name of the setting, the name of its environment variable."),
    col("setting_value", Text, Export, "The value saved in the settings dialog, as text."),
    col("changed_at", Time, Export, "Time of the save."),
    col("username", Text, Export, "User who saved the value."),
];

static RECORDER_LOGIN: [Column; 4] = [
    col("slot", Text, Exclude, "Fixed key of the only row of the credential table."),
    col("username", Name, Exclude, "The SmartGuard user the recorder signs in with: part of the credential, excluded with it."),
    col("sealed_password", Text, Exclude, "Secret: the password of that user, encrypted with the key of the data directory."),
    col("changed_at", Time, Exclude, "Time the credential was stored: part of the credential, excluded with it."),
];

static RECORDER_TIMING: [Column; 3] = [
    col("since", Time, Export, "From this time on the samples were stored with this interval and keepalive."),
    col("interval_seconds", Int, Export, "Configured recording interval in seconds."),
    col("keepalive_seconds", Int, Export, "Configured keepalive period in seconds; unchanged readings may be stored early according to the recording timing policy."),
];

static ENERGY_QUARTER: [Column; 4] = [
    col("bucket", Time, Export, "Start of the 15-minute bucket."),
    col("consumer", Text, Export, "Consumer code. In heating@N and cooling@N, N identifies possible circuits during the interval: add 1 for circuit 1/1, 2 for 1/2 and 4 for 1/3. Older heating and cooling rows carry no circuit selection."),
    col("amount", Float, Export, "Estimated energy in kWh for the heat pump consumers; hours switched on for the immersion heaters (heater_buffer, heater_hot_water). amount_unit names the unit of each row. Computed from the recorded values, not metered."),
    col("covered", Int, Export, "Seconds of the bucket covered by known input values: power for heat-pump consumers, switching state for electric heating elements."),
];

static ENERGY_PAUSE: [Column; 4] = [
    col("t", Time, Export, "End of the compressor pause, when heating resumed."),
    col("a", Float, Export, "Cooling rate of the supply water in circuit 1/1, in kelvins per hour."),
    col("b", Float, Export, "Cooling rate of the supply water in circuit 1/2, in kelvins per hour."),
    col("c", Float, Export, "Cooling rate of the supply water in circuit 1/3, in kelvins per hour."),
];

static ENERGY_SETTINGS: [Column; 2] = [
    col("name", Text, Export, "options: allocation of the fixed fees and assignment of the consumption; period:<date>: one tariff period from that date on."),
    col("document", Json, Export, "The stored document: price components, tariff template, windows, fees and manual edits."),
];

static ENERGY_MODEL_TOPOLOGY: [Column; 3] = [
    col("id", Int, Helper, "Internal key for the current installation."),
    col("signature", Text, Export, "Archived identifier of the device and circuit configuration."),
    col("since_time", Int, Export, "Unix time of the last recorded change to this configuration. Zero means an earlier change time was unavailable."),
];

static USER_VIEW: [Column; 4] = [
    col("user_key", Text, Exclude, "SHA-256 of the identity of a user; the export holds only the row of the user who exports."),
    col("view_level", Text, Export, "Display level of the user who exports: beginner, standard or expert."),
    col("layout", Json, Export, "The requesting user's overview arrangement relative to the default for the selected display level."),
    col("changed_at", Time, Export, "Time of the last save."),
];

pub static TABLES: [Table; 13] = [
    Table {
        name: "history_raw",
        kind: DataKind::Measured,
        note: "All retained device readings. The recorder stores changed values, including unavailable readings, and periodically repeats unchanged values according to the recorded timing settings. recorder_timing describes the intervals used to interpret these sparse rows.",
        area: Some(Area::Series),
        key: &["series", "t"],
        earliest: Some("t"),
        latest: Some("t"),
        retention: Retention::Raw,
        own_rows: None,
        columns: &HISTORY_RAW,
    },
    Table {
        name: "history_aggregate",
        kind: DataKind::Aggregated,
        note: "Minimum, time-weighted average and maximum per series and 15 minutes, computed from the measured values.",
        area: Some(Area::Series),
        key: &["series", "bucket"],
        earliest: Some("bucket"),
        latest: Some("bucket"),
        retention: Retention::Aggregate,
        own_rows: None,
        columns: &HISTORY_AGGREGATE,
    },
    Table {
        name: "history_meta",
        kind: DataKind::Metadata,
        note: "Counters of the recording: how far the aggregation and the energy calculation reached, and the versions.",
        area: Some(Area::Series),
        key: &["name"],
        earliest: None,
        latest: None,
        retention: Retention::Always,
        own_rows: None,
        columns: &HISTORY_META,
    },
    Table {
        name: "settings_history",
        kind: DataKind::Log,
        note: "The values of the device settings over time: one row per value, with its first and last read (observation intervals, not change events).",
        area: Some(Area::Log),
        key: &["unit", "datapoint", "since"],
        earliest: Some("since"),
        latest: Some("seen"),
        retention: Retention::Changes,
        own_rows: None,
        columns: &SETTINGS_HISTORY,
    },
    Table {
        name: "change_log",
        kind: DataKind::Log,
        note: "The change events: every change of a device setting or of a setting of this service, with the user, the way he signed in and the origin. It can hold changes of configuration that is no longer current.",
        area: Some(Area::Log),
        key: &["change_id"],
        earliest: Some("changed_at"),
        latest: Some("changed_at"),
        retention: Retention::Changes,
        own_rows: None,
        columns: &CHANGE_LOG,
    },
    Table {
        name: "operating_settings",
        kind: DataKind::Configuration,
        note: "The values saved in the settings dialog; they take precedence over the environment variables.",
        area: Some(Area::Config),
        key: &["name"],
        earliest: Some("changed_at"),
        latest: Some("changed_at"),
        retention: Retention::Always,
        own_rows: None,
        columns: &OPERATING_SETTINGS,
    },
    Table {
        name: "recorder_login",
        kind: DataKind::Configuration,
        note: "The credential of the recorder: excluded completely, with every column.",
        area: None,
        key: &["slot"],
        earliest: None,
        latest: None,
        retention: Retention::Always,
        own_rows: None,
        columns: &RECORDER_LOGIN,
    },
    Table {
        name: "recorder_timing",
        kind: DataKind::Metadata,
        note: "The interval and keepalive the samples were stored with, by the time they took effect.",
        area: Some(Area::Series),
        key: &["since"],
        earliest: Some("since"),
        latest: Some("since"),
        retention: Retention::Always,
        own_rows: None,
        columns: &RECORDER_TIMING,
    },
    Table {
        name: "energy_quarter",
        kind: DataKind::Estimated,
        note: "The energy per consumer and 15 minutes, estimated from the recorded electrical power of the heat pumps and the on-time of the immersion heaters.",
        area: Some(Area::Series),
        key: &["bucket", "consumer"],
        earliest: Some("bucket"),
        latest: Some("bucket"),
        retention: Retention::Always,
        own_rows: None,
        columns: &ENERGY_QUARTER,
    },
    Table {
        name: "energy_pause",
        kind: DataKind::Aggregated,
        note: "Supply-water cooling rates during completed compressor pauses of at least ten minutes with usable readings from at least two heating circuits. Zero means no net cooling across the sample pairs. Null means no usable rate for that circuit.",
        area: Some(Area::Series),
        key: &["t"],
        earliest: Some("t"),
        latest: Some("t"),
        retention: Retention::Always,
        own_rows: None,
        columns: &ENERGY_PAUSE,
    },
    Table {
        name: "energy_model_topology",
        kind: DataKind::Metadata,
        note: "Archived device and circuit configuration, when present. A new installation has no entries in this table.",
        area: Some(Area::Series),
        key: &["id"],
        earliest: None,
        latest: None,
        retention: Retention::Always,
        own_rows: None,
        columns: &ENERGY_MODEL_TOPOLOGY,
    },
    Table {
        name: "energy_settings",
        kind: DataKind::Configuration,
        note: "The tariff periods with price components, template, windows and fees, and the allocation and assignment options.",
        area: Some(Area::Config),
        key: &["name"],
        earliest: None,
        latest: None,
        retention: Retention::Always,
        own_rows: None,
        columns: &ENERGY_SETTINGS,
    },
    Table {
        name: "user_view",
        kind: DataKind::Configuration,
        note: "The display level and overview arrangement of the user who exports; the views of other users are not exported.",
        area: Some(Area::Config),
        key: &["user_key"],
        earliest: Some("changed_at"),
        latest: Some("changed_at"),
        retention: Retention::Always,
        own_rows: Some("user_key"),
        columns: &USER_VIEW,
    },
];

/// The columns a table has in the database and the export reads or writes.
fn selected(table: &Table) -> Vec<&'static Column> {
    table.columns.iter().filter(|c| c.decision != Decision::Exclude).collect()
}

/// The unit of `energy_quarter.amount` of a consumer: kWh, or hours for an immersion heater; none
/// for a code the program does not know.
fn amount_unit(consumer: &str) -> Option<&'static str> {
    crate::energy::EnergyRow::parse_storage_code(consumer).map(|(c, _)| if c.heater() { "h" } else { "kWh" })
}

/// One column of the CSV file and of the table in the JSON file.
#[derive(Clone, Debug)]
struct Field {
    name: String,
    kind: Kind,
    /// Where the value stands in the cells of a row read.
    index: usize,
    /// The ISO 8601 text of a time column.
    iso: bool,
    /// The unit of the amount, derived from the consumer of the row.
    amount_unit: bool,
}

struct Layout {
    selected: Vec<&'static Column>,
    fields: Vec<Field>,
    /// The places of the key columns among the cells.
    keys: Vec<usize>,
}

impl Layout {
    fn new(table: &'static Table) -> Layout {
        let selected = selected(table);
        let mut fields = Vec::new();
        for (index, column) in selected.iter().enumerate().filter(|(_, c)| c.decision == Decision::Export) {
            fields.push(Field { name: column.name.to_owned(), kind: column.kind, index, iso: false, amount_unit: false });
            if column.kind == Kind::Time {
                fields.push(Field { name: format!("{}_iso", column.name), kind: Kind::Text, index, iso: true, amount_unit: false });
            }
            if table.name == "energy_quarter" && column.name == "amount" {
                let consumer = selected.iter().position(|c| c.name == "consumer").expect("energy_quarter has a consumer");
                fields.push(Field { name: "amount_unit".into(), kind: Kind::Text, index: consumer, iso: false, amount_unit: true });
            }
        }
        let keys = if table.own_rows.is_some() {
            Vec::new()
        } else {
            table.key.iter().map(|k| selected.iter().position(|c| c.name == *k).expect("every key column is read")).collect()
        };
        Layout { selected, fields, keys }
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.selected.iter().position(|c| c.name == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
}

impl Cell {
    fn text(&self) -> Option<&str> {
        match self {
            Cell::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// Why an export stopped, with the cause for the log and for the answer of the check.
#[derive(Debug)]
pub struct ExportError {
    pub message: String,
    /// The download was closed by the client; no failure of the service.
    pub cancelled: bool,
}

impl ExportError {
    fn new(message: impl Into<String>) -> ExportError {
        ExportError { message: message.into(), cancelled: false }
    }

    fn database(what: impl std::fmt::Display, error: sqlx::Error) -> ExportError {
        ExportError::new(format!("{what}: {error}"))
    }

    fn cancelled() -> ExportError {
        ExportError { message: "the download was closed before the export ended".into(), cancelled: true }
    }

    fn api(&self) -> ApiError {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "export_database",
            format!("the history database cannot be read for the export: {}", self.message),
            json!({ "detail": self.message }),
        )
    }
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<zip::result::ZipError> for ExportError {
    fn from(error: zip::result::ZipError) -> ExportError {
        ExportError::new(format!("the archive cannot be written: {error}"))
    }
}

impl From<io::Error> for ExportError {
    fn from(error: io::Error) -> ExportError {
        ExportError::new(format!("the output cannot be written: {error}"))
    }
}

fn no_database() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "export_no_database", "the export reads the history database, and none is set up", json!({}))
}

fn busy() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "export_busy", "another export is running; the service exports one at a time", json!({}))
}

/// Year, month, day, hour, minute and second of a time in UTC; `None` outside the years 1 to 9999.
pub fn civil(t: i64) -> Option<(i64, u32, u32, u32, u32, u32)> {
    if !(-62_135_596_800..=253_402_300_799).contains(&t) {
        return None;
    }
    let days = t.div_euclid(86_400);
    let seconds = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Some((year, month as u32, day as u32, (seconds / 3600) as u32, (seconds % 3600 / 60) as u32, (seconds % 60) as u32))
}

/// A time as ISO 8601 with its offset; the service keeps no time zone, so the offset is +00:00.
pub fn iso(t: i64) -> Option<String> {
    civil(t).map(|(year, month, day, hour, minute, second)| format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}+00:00"))
}

/// The name of the download without its extension: `meiertobler-export-<date>-<time>`, in UTC.
pub fn file_stem(t: i64) -> String {
    let (year, month, day, hour, minute, second) = civil(t).unwrap_or((1970, 1, 1, 0, 0, 0));
    format!("meiertobler-export-{year:04}-{month:02}-{day:02}-{hour:02}{minute:02}{second:02}")
}

/// Writes a CSV field. A text that a spreadsheet would read as a formula gets a leading apostrophe
/// where `guard` is set; the JSON file holds the exact text.
fn csv_text(out: &mut Vec<u8>, text: &str, guard: bool) {
    let guarded = guard && text.starts_with(FORMULA_START);
    if guarded || text.contains([';', '"', '\r', '\n']) {
        out.push(b'"');
        if guarded {
            out.push(b'\'');
        }
        for byte in text.bytes() {
            if byte == b'"' {
                out.push(b'"');
            }
            out.push(byte);
        }
        out.push(b'"');
    } else {
        out.extend_from_slice(text.as_bytes());
    }
}

fn write_csv_row(out: &mut Vec<u8>, fields: &[Field], cells: &[Cell]) {
    for (n, field) in fields.iter().enumerate() {
        if n > 0 {
            out.push(CSV_SEPARATOR);
        }
        if field.amount_unit {
            if let Some(unit) = cells[field.index].text().and_then(amount_unit) {
                out.extend_from_slice(unit.as_bytes());
            }
            continue;
        }
        match (&cells[field.index], field.iso) {
            (Cell::Null, _) => {}
            (Cell::Int(t), true) => {
                if let Some(text) = iso(*t) {
                    out.extend_from_slice(text.as_bytes());
                }
            }
            (Cell::Int(i), false) => {
                let _ = write!(out, "{i}");
            }
            (Cell::Float(f), _) => {
                let _ = write!(out, "{f}");
            }
            (Cell::Text(text), _) => csv_text(out, text, matches!(field.kind, Kind::Text | Kind::Name) && !field.iso),
        }
    }
    out.extend_from_slice(b"\r\n");
}

fn json_string(out: &mut Vec<u8>, text: &str) {
    let _ = serde_json::to_writer(&mut *out, text);
}

fn write_json_row(out: &mut Vec<u8>, fields: &[Field], cells: &[Cell]) {
    out.push(b'[');
    for (n, field) in fields.iter().enumerate() {
        if n > 0 {
            out.push(b',');
        }
        if field.amount_unit {
            match cells[field.index].text().and_then(amount_unit) {
                Some(unit) => json_string(out, unit),
                None => out.extend_from_slice(b"null"),
            }
            continue;
        }
        match (&cells[field.index], field.iso) {
            (Cell::Null, _) => out.extend_from_slice(b"null"),
            (Cell::Int(t), true) => match iso(*t) {
                Some(text) => json_string(out, &text),
                None => out.extend_from_slice(b"null"),
            },
            (Cell::Int(i), false) => {
                let _ = write!(out, "{i}");
            }
            (Cell::Float(f), _) => match serde_json::Number::from_f64(*f) {
                Some(number) => {
                    let _ = write!(out, "{number}");
                }
                None => json_string(out, &f.to_string()),
            },
            (Cell::Text(text), _) if field.kind == Kind::Json => match serde_json::from_str::<Value>(text) {
                Ok(value) => {
                    let _ = serde_json::to_writer(&mut *out, &value);
                }
                Err(_) => {
                    let _ = serde_json::to_writer(&mut *out, &json!({ "unparsed": text }));
                }
            },
            (Cell::Text(text), _) => json_string(out, text),
        }
    }
    out.push(b']');
}

/// Decodes the stored user names and applies the privacy projection of the change history: of an
/// entry of another user, of an unknown user or of an owner that cannot be read, every item that
/// cannot be projected safely is replaced completely, and the layout items by their mark. The
/// event keeps its time and actor. The raw text of such an entry never leaves.
fn shape(table: &Table, layout: &Layout, cells: &mut [Cell], identity: &str) {
    let encoding = (table.name == "change_log").then(|| layout.position("username_encoding")).flatten().and_then(|i| cells[i].text().map(str::to_owned));
    // Ownership is proven by the stored owner exactly: JSON text of a string that equals the
    // identity of the caller. A stored owner that is no valid JSON string, whatever its raw text,
    // proves nothing; the decoding with a fallback below serves the output only.
    let owned = table.name == "change_log"
        && layout
            .position("actor_identity")
            .and_then(|i| cells[i].text())
            .is_some_and(|stored| serde_json::from_str::<String>(stored).is_ok_and(|owner| owner == identity));
    for (index, column) in layout.selected.iter().enumerate() {
        if column.kind != Kind::Name {
            continue;
        }
        let used = if column.name == "username" && table.name == "change_log" { encoding.as_deref() } else { Some(ACTOR_JSON) };
        if let Cell::Text(stored) = &cells[index] {
            let decoded = decode_actor(stored, used);
            cells[index] = Cell::Text(decoded);
        }
    }
    if table.name != "change_log" {
        return;
    }
    let Some(items) = layout.position("items") else { return };
    if owned {
        return;
    }
    let projected = match &cells[items] {
        Cell::Null => return,
        Cell::Text(text) => serde_json::from_str::<Vec<SettingItem>>(text).ok().and_then(|mut list| {
            hide_layouts(list.iter_mut());
            serde_json::to_string(&list).ok()
        }),
        _ => None,
    };
    cells[items] = Cell::Text(projected.unwrap_or_else(|| UNREADABLE_ITEMS.to_owned()));
}

/// The rows of one table counted inside the snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Measure {
    rows: i64,
    earliest: Option<i64>,
    latest: Option<i64>,
}

struct Part {
    table: &'static Table,
    layout: Layout,
    filter: Option<Cell>,
    measure: Measure,
}

/// The key of the row a user of `own_rows` tables may read: his own.
fn filter_of(table: &Table, identity: &str) -> Option<Cell> {
    table.own_rows.map(|_| Cell::Text(user_key(identity)))
}

/// A database snapshot: one read-only transaction on a connection of its own, whose reads all see
/// the database as it was when the transaction began. Recording goes on beside it.
struct Snapshot {
    connection: sqlx::pool::PoolConnection<sqlx::Any>,
    dialect: Dialect,
}

pub fn snapshot_method(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::MySql => "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY at isolation level REPEATABLE READ",
        Dialect::Postgres => "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY",
    }
}

impl Snapshot {
    async fn open(store: &Store) -> Result<Snapshot, ExportError> {
        let dialect = store.dialect();
        let mut connection = store.pool().acquire().await.map_err(|e| ExportError::database("no database connection", e))?;
        // a connection that holds a transaction goes back to the pool as it is; this one is closed instead
        connection.close_on_drop();
        let statements: &[&'static str] = match dialect {
            Dialect::MySql => &["SET TRANSACTION ISOLATION LEVEL REPEATABLE READ", "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY"],
            Dialect::Postgres => &["BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY"],
        };
        for statement in statements {
            sqlx::raw_sql(*statement).execute(&mut *connection).await.map_err(|e| ExportError::database("the snapshot cannot be opened", e))?;
        }
        Ok(Snapshot { connection, dialect })
    }

    async fn close(mut self) {
        if let Err(error) = sqlx::raw_sql("ROLLBACK").execute(&mut *self.connection).await {
            tracing::warn!(%error, "the snapshot of the export is not ended; its connection is closed");
        }
    }
}

async fn measure(connection: &mut AnyConnection, dialect: Dialect, table: &Table, filter: Option<&Cell>) -> Result<Measure, ExportError> {
    let times = table.earliest.zip(table.latest);
    let select = match times {
        Some((earliest, latest)) => format!("COUNT(*), MIN({earliest}), MAX({latest})"),
        None => "COUNT(*)".to_owned(),
    };
    let clause = table.own_rows.map(|column| format!(" WHERE {column} = ?")).unwrap_or_default();
    let mut query = sqlx::query(AssertSqlSafe(dialect.sql(&format!("SELECT {select} FROM {}{clause}", table.name))));
    if let Some(Cell::Text(value)) = filter {
        query = query.bind(value.clone());
    }
    let fail = |e| ExportError::database(format!("the rows of {} cannot be counted", table.name), e);
    let row = query.fetch_one(&mut *connection).await.map_err(fail)?;
    let rows: i64 = row.try_get(0).map_err(fail)?;
    let (earliest, latest) = match times {
        Some(_) => (row.try_get::<Option<i64>, _>(1).map_err(fail)?, row.try_get::<Option<i64>, _>(2).map_err(fail)?),
        None => (None, None),
    };
    Ok(Measure { rows, earliest, latest })
}

fn read_cells(row: &sqlx::any::AnyRow, columns: &[&Column]) -> Result<Vec<Cell>, sqlx::Error> {
    columns
        .iter()
        .enumerate()
        .map(|(i, column)| {
            Ok(match column.kind {
                Kind::Int | Kind::Time => row.try_get::<Option<i64>, _>(i)?.map_or(Cell::Null, Cell::Int),
                Kind::Float => row.try_get::<Option<f64>, _>(i)?.map_or(Cell::Null, Cell::Float),
                Kind::Text | Kind::Json | Kind::Name => row.try_get::<Option<String>, _>(i)?.map_or(Cell::Null, Cell::Text),
            })
        })
        .collect()
}

/// Reads a table in pages of `BATCH_ROWS` rows by its primary key: each page starts after the last
/// key of the one before, so no page skips or repeats a row. The rows of a page are read one by one
/// from the database and written to the output one by one, so neither a page nor the output buffer
/// is held in memory whole: the buffer holds its byte budget and one record.
struct Pager<'a> {
    part: &'a Part,
    last: Option<Vec<Cell>>,
    done: bool,
}

impl<'a> Pager<'a> {
    fn new(part: &'a Part) -> Pager<'a> {
        Pager { part, last: None, done: false }
    }

    fn finished(&self) -> bool {
        self.done
    }

    /// Reads the next page. `render` writes a row, in the form of the file, into the line it is
    /// given; the line goes to `sink` at once, and the sink passes its bytes on at its budget.
    async fn page<F>(&mut self, connection: &mut AnyConnection, dialect: Dialect, sink: &mut Sink, mut render: F) -> Result<(), ExportError>
    where
        F: FnMut(Vec<Cell>, &mut Vec<u8>),
    {
        if self.done {
            return Ok(());
        }
        let (table, layout) = (self.part.table, &self.part.layout);
        let columns = layout.selected.iter().map(|c| c.name).collect::<Vec<_>>().join(", ");
        let mut binds: Vec<Cell> = Vec::new();
        let mut conditions: Vec<String> = Vec::new();
        if let (Some(column), Some(value)) = (table.own_rows, &self.part.filter) {
            conditions.push(format!("{column} = ?"));
            binds.push(value.clone());
        }
        if let Some(last) = &self.last {
            let names = table.key.join(", ");
            conditions.push(if table.key.len() == 1 {
                format!("{names} > ?")
            } else {
                format!("({names}) > ({})", vec!["?"; table.key.len()].join(", "))
            });
            binds.extend(last.iter().cloned());
        }
        let clause = if conditions.is_empty() { String::new() } else { format!(" WHERE {}", conditions.join(" AND ")) };
        let sql = format!("SELECT {columns} FROM {}{clause} ORDER BY {} LIMIT ?", table.name, table.key.join(", "));
        let mut query = sqlx::query(AssertSqlSafe(dialect.sql(&sql)));
        for cell in &binds {
            query = match cell {
                Cell::Text(text) => query.bind(text.clone()),
                Cell::Int(number) => query.bind(*number),
                Cell::Float(number) => query.bind(*number),
                Cell::Null => query,
            };
        }
        let mut rows = query.bind(BATCH_ROWS as i64).fetch(&mut *connection);
        let (mut count, mut last, mut line) = (0usize, None, Vec::new());
        while let Some(row) = rows.try_next().await.map_err(|e| ExportError::database(format!("{} cannot be read", table.name), e))? {
            let cells = read_cells(&row, &layout.selected).map_err(|e| ExportError::database(format!("a row of {} cannot be read", table.name), e))?;
            last = Some(layout.keys.iter().map(|i| cells[*i].clone()).collect::<Vec<_>>());
            line.clear();
            render(cells, &mut line);
            sink.write(&line).await?;
            count += 1;
        }
        drop(rows);
        if let Some(job) = &sink.progress {
            job.advance(count as u64);
        }
        // a table with one row per user holds at most the row asked for
        if count < BATCH_ROWS || table.own_rows.is_some() {
            self.done = true;
        }
        if last.is_some() {
            self.last = last;
        }
        Ok(())
    }
}

/// What the file says about a table: counts, the first and the last time, and its retention.
fn summary(part: &Part, operating: &Operating) -> Value {
    let (table, measure) = (part.table, part.measure);
    json!({
        "name": table.name,
        "area": table.area.map(Area::code),
        "data_kind": table.kind.code(),
        "rows": measure.rows,
        "earliest": measure.earliest,
        "earliest_iso": measure.earliest.and_then(iso),
        "latest": measure.latest,
        "latest_iso": measure.latest.and_then(iso),
        "retention_rule": table.retention.rule(),
        "retention_seconds": table.retention.seconds(operating),
    })
}

fn table_info(part: &Part, operating: &Operating) -> Value {
    let mut info = summary(part, operating);
    let columns: Vec<Value> = part
        .layout
        .fields
        .iter()
        .map(|field| {
            let (kind, note) = if field.iso {
                ("text", "The time of the column before as ISO 8601 with its offset.".to_owned())
            } else if field.amount_unit {
                ("text", "The unit of amount in this row: kWh for the heat pump consumers, h (hours switched on) for the immersion heaters; null for a consumer code this version does not know.".to_owned())
            } else {
                let column = part.layout.selected[field.index];
                (column.kind.code(), column.note.to_owned())
            };
            json!({ "name": field.name, "type": kind, "note": note })
        })
        .collect();
    if let Value::Object(map) = &mut info {
        map.insert("description".into(), json!(part.table.note));
        map.insert("source_table".into(), json!(part.table.name));
        map.insert("earliest_column".into(), json!(part.table.earliest));
        map.insert("latest_column".into(), json!(part.table.latest));
        map.insert("columns".into(), Value::Array(columns));
    }
    info
}

struct Plan {
    /// What is served: the choice without the areas a service without a database cannot serve.
    selection: Selection,
    parts: Vec<Part>,
    header: Value,
    operating: Operating,
    identity: String,
    started: i64,
    /// Whether selected stored tables are read from a database snapshot after device capture.
    database: bool,
    /// The selected fresh device capture, with the earlier monitor round under recorder_snapshot; null when unselected.
    current: Value,
    effective: Value,
    /// What the page passed of the settings this browser keeps: validated, or `not_provided`.
    browser: Value,
}

impl Plan {
    fn parts_of(&self, area: Area) -> impl Iterator<Item = &Part> {
        self.parts.iter().filter(move |p| p.table.area == Some(area))
    }
}

/// The fixed explanations of the JSON file, instead of a separate description file.
fn explanations(selection: Selection) -> Value {
    let mut out = serde_json::Map::new();
    let mut put = |key: &str, text: &str| {
        out.insert(key.to_owned(), json!(text));
    };
    put("time", "Seconds since 1970-01-01T00:00:00Z; where a time column has a column of the same name with the suffix _iso, that is the same time as ISO 8601 with its offset. The service keeps no time zone: every time is UTC (+00:00).");
    if selection.current || selection.series || selection.log {
        put("unit_null", "unit null means no unit is specified. A known datapoint can be a switch or option with no physical unit. For an unknown catalogue series, the unit is unavailable. Reading availability is recorded separately.");
        put("series_dictionary", "Metadata for each exported series: part, datapoint number, catalogue name, type, unit, scale, range, options and access. Unknown series retain their original key and set catalogue_known to false.");
    }
    if selection.current {
        put("current", "Current observations are fresh sequential GETs of every readable catalogue point of the controller and discovered enabled parts. Each records raw JSON, its interpreted Reading, HTTP status, request start and completion. States are value, missing, invalid, failed or not_attempted. Missing means null or the missing-sensor value -273.15; invalid means an uninterpretable value. Local point failures do not omit later points. A global login, connection, trust or timeout failure stops further requests and leaves explicit not_attempted rows. These times do not represent simultaneous sensor measurements. Discovery and device capture precede the database transaction. recorder_snapshot separately preserves the earlier monitor round, original observation times, age and stale flags. Credentials are redacted; non-JSON response text is omitted.");
    }
    if selection.series {
        put("value_null", "A value null in the readings is a reading without a value: the recorder stores the same for a sensor that is not connected and for a read that failed or was invalid, so the cause cannot be told.");
        put("sparse_readings", "The recorder stores changed values, including unavailable readings, and periodically repeats unchanged values according to the recorded timing settings. A stored value's validity depends on recorder_timing and the next observation; a gap can end validity before the next stored sample.");
        put("energy_quarter", "amount is kWh for heat-pump electricity and hours switched on for immersion heaters. amount_unit gives the unit and covered gives the seconds with known inputs. The pump_total code preserves the full amount derived from recorded heat-pump electrical power where assignment is incomplete or power is zero. pump_total includes the assigned heat-pump amounts in the same bucket. An @ suffix lists plausible recipients as a bit mask. Bits 0 to 2 identify the heating circuits and bit 3 identifies hot water. The historical other code is an additional amount and is preserved as stored.");
        put("values", "Values are as the recorder stored them; the catalogue scale is not applied.");
    }
    if selection.log {
        put("log", "Change events and observation intervals are separate datasets. An event records a change time or the interval in which a change was detected. Observation intervals record the first and last reads with a setting value.");
    }
    put("single_file", "integrity.complete is written after all selected JSON datasets are complete. A truncated JSON document is incomplete.");
    Value::Object(out)
}

#[allow(clippy::too_many_arguments)]
fn header(state: &AppState, dialect: Option<Dialect>, active: &Active, started: i64, requested: Selection, refused: &[&str], selection: Selection, parts: &[Part], operating: &Operating) -> Value {
    let catalogue = Catalogue::embedded();
    let excluded: Vec<Value> = TABLES
        .iter()
        .flat_map(|t| {
            t.columns.iter().filter(|c| c.decision == Decision::Exclude).map(move |c| json!({ "table": t.name, "column": c.name, "reason": c.note }))
        })
        .collect();
    let timing = operating.timing();
    let database = dialect.map(|d| match d {
        Dialect::MySql => "MariaDB or MySQL",
        Dialect::Postgres => "PostgreSQL",
    });
    let unavailable: Vec<Value> = refused.iter().map(|area| json!({ "area": area, "reason": "no_database" })).collect();
    let tables: Vec<Value> = parts.iter().map(|p| summary(p, operating)).collect();
    let recorded: Vec<String> = state.recorder_status.lock().expect("status lock").series.clone();
    let areas: Vec<Value> = selection.codes().into_iter().filter_map(Area::parse).map(|a| json!({ "area": a.code(), "description": a.note() })).collect();
    json!({
        "schema_version": FORMAT_VERSION,
        "app_version": env!("CARGO_PKG_VERSION"),
        "exported_at": started,
        "exported_at_iso": iso(started),
        "time_zone": "UTC",
        "utc_offset": "+00:00",
        "requested": { "areas": requested.codes(), "csv": requested.csv },
        "selection": { "areas": selection.codes(), "csv": selection.csv },
        "unavailable": unavailable,
        "database": database,
        "snapshot": dialect.map(snapshot_method),
        "device_serial": active.serial,
        "catalogue": {
            "sha256": crate::trust::hex(&sha2::Sha256::digest(catalogue::SOURCE.as_bytes())),
            "datapoints": catalogue.datapoints.len(),
            "source": "datapoints.json of the manufacturer document, built into the service",
        },
        "recording": {
            "interval_seconds": timing.interval,
            "keepalive_seconds": timing.keepalive,
            "series_in_use": recorded,
        },
        "retention": {
            "raw_seconds": Retention::Raw.seconds(operating),
            "aggregate_seconds": Retention::Aggregate.seconds(operating),
            "changes_seconds": Retention::Changes.seconds(operating),
        },
        "explanations": explanations(selection),
        "areas": areas,
        "tables": tables,
        "excluded": excluded,
        "privacy": {
            "who_may_export": "every signed-in user, with what he may read in the interface",
            "other_users": "Other users' overview layouts are redacted in audit events. Items that cannot be safely projected for another or unknown user are redacted entirely. Only the requesting user's saved view is included.",
            "recorder_login": "excluded completely, with every column",
            "browser_preferences": "Includes the browser settings supplied with the export: current language and, when stored locally, display level and overview layout. source not_provided means no browser settings were supplied.",
        },
    })
}

fn redact_device(value: &mut Value, active: &Active) {
    match value {
        Value::Object(map) => {
            if map.get("code").and_then(Value::as_str) == Some("invalid_response") {
                map.insert("message".into(), json!("the SmartGuard response cannot be interpreted; unstructured text is omitted"));
                map.insert("params".into(), json!({"detail":"unstructured response text omitted"}));
            }
            for (key, value) in map {
                let key = key.to_ascii_lowercase();
                if key == "key" || key.ends_with("_key") || key.contains("privatekey") || key.contains("apikey") || ["password", "passwort", "token", "secret", "credentials", "authorization"].iter().any(|word| key.contains(word)) {
                    *value = json!("<redacted>");
                } else if matches!(key.as_str(), "raw_text" | "body") && value.is_string() {
                    match serde_json::from_str::<Value>(value.as_str().unwrap_or_default()) {
                        Ok(mut parsed) => {
                            redact_device(&mut parsed, active);
                            *value = json!(parsed.to_string());
                        }
                        Err(_) => *value = Value::Null,
                    }
                } else {
                    redact_device(value, active);
                }
            }
        }
        Value::Array(values) => values.iter_mut().for_each(|value| redact_device(value, active)),
        Value::String(text) => {
            for secret in [&active.credentials.password, &active.csrf, &active.id] {
                if !secret.is_empty() {
                    *text = text.replace(secret.as_str(), "<redacted>");
                }
            }
        }
        _ => {}
    }
}

async fn capture_document(state: &AppState, active: &Active, path: &str) -> Result<(Value, Option<Value>), ApiError> {
    let requested = unix_now();
    let answer = state.device.get_response(&active.credentials, path).await;
    let completed = unix_now();
    let mut row = json!({
        "path":path, "state":"failed", "raw":null, "raw_text":null, "http_status":null, "error":null,
        "requested_at":requested, "requested_at_iso":iso(requested),
        "completed_at":completed, "completed_at_iso":iso(completed), "received_at":null, "received_at_iso":null,
    });
    let answer = answer.and_then(|(status, text)| {
        row["http_status"] = json!(status);
        row["received_at"] = json!(completed);
        row["received_at_iso"] = json!(iso(completed));
        row["raw_text"] = json!(text);
        row["raw"] = serde_json::from_str(&text).unwrap_or(Value::Null);
        Device::parse_response(status, &text)
    });
    let mut stopped = None;
    match answer {
        Ok(_) => row["state"] = json!("value"),
        Err(error) => {
            let stop = error.stops_capture();
            let error = in_session(state, active, error);
            if error.status == StatusCode::UNAUTHORIZED { return Err(error); }
            let mut reason = serde_json::to_value(ErrorBody::from(error)).expect("an error is JSON");
            redact_device(&mut reason, active);
            row["error"] = reason.clone();
            if stop { stopped = Some(reason); }
        }
    }
    redact_device(&mut row, active);
    Ok((row, stopped))
}

fn failed_capture(started: i64, recorder: Value, device: Value, error: Value) -> Value {
    let finished = unix_now();
    json!({
        "source":"fresh device capture failed; no fresh point observations",
        "capture_state":"failed", "capture_error":error, "raw_policy":DEVICE_RAW_POLICY,
        "capture_started_at":started, "capture_started_at_iso":iso(started),
        "capture_finished_at":finished, "capture_finished_at_iso":iso(finished),
        "device":device, "discovery":null, "observations":[], "attempted":0, "failed":0, "all_attempted":false,
        "recorder_snapshot":recorder,
    })
}

async fn capture_current(state: &AppState, active: &Active, progress: Option<&jobs::Job>) -> Result<Value, ApiError> {
    let operating = state.operating();
    let started = unix_now();
    let mut recorder = current_value(state, unix_now, &operating);
    if let Some(error) = recorder.get_mut("recorder").and_then(|recorder| recorder.get_mut("last_error")) {
        redact_device(error, active);
    }
    let mut device = json!({});
    let mut stopped = None;
    for (name, path) in [("identity", IDENTITY_PATH), ("versions", VERSIONS_PATH)] {
        if let Some(reason) = &stopped {
            device[name] = json!({"path":path,"state":"not_attempted","error":reason,"raw":null,"raw_text":null,"http_status":null,"requested_at":null,"requested_at_iso":null,"received_at":null,"received_at_iso":null,"completed_at":null,"completed_at_iso":null});
        } else {
            let (row, stop) = capture_document(state, active, path).await?;
            device[name] = row;
            stopped = stop;
        }
    }
    if let Some(error) = stopped {
        return Ok(failed_capture(started, recorder, device, error));
    }
    let discovery = match discover_for_export(state, &active.credentials, active.serial).await {
        Ok(discovery) => discovery,
        Err(error) => {
            let unauthorized = error == DeviceError::Unauthorized;
            let error = in_session(state, active, error);
            if unauthorized {
                return Err(error);
            }
            let mut error = serde_json::to_value(ErrorBody::from(error)).expect("an error is JSON");
            redact_device(&mut error, active);
            return Ok(failed_capture(started, recorder, device, error));
        }
    };
    let discovered = unix_now();
    let catalogue = Catalogue::embedded();
    let points: Vec<_> = recorded_series(catalogue, &discovery.enabled()).into_iter().map(|series| (series.unit, catalogue.find(series.unit, series.id).expect("the captured series comes from the catalogue"))).collect();
    let mut observations = Vec::with_capacity(points.len());
    if let Some(job) = progress {
        job.phase("device", Some(points.len() as u64));
    }
    let mut stopped = None::<Value>;
    let mut failed = 0usize;
    let mut attempted = 0usize;
    for (unit, dp) in points {
        let mut row = series_context(&Series::new(unit, dp.id).key());
        if let Some(error) = &stopped {
            row["state"] = json!("not_attempted");
            row["raw"] = Value::Null;
            row["raw_text"] = Value::Null;
            row["http_status"] = Value::Null;
            row["raw_value"] = Value::Null;
            row["reading"] = Value::Null;
            row["value"] = Value::Null;
            row["requested_at"] = Value::Null;
            row["requested_at_iso"] = Value::Null;
            row["received_at"] = Value::Null;
            row["received_at_iso"] = Value::Null;
            row["completed_at"] = Value::Null;
            row["completed_at_iso"] = Value::Null;
            row["t"] = Value::Null;
            row["t_iso"] = Value::Null;
            row["error"] = error.clone();
            redact_device(&mut row, active);
            observations.push(row);
            if let Some(job) = progress { job.advance(1); }
            continue;
        }
        attempted += 1;
        let requested = unix_now();
        let answer = state.device.get_response(&active.credentials, &unit.datapoint_path(active.serial, dp.id)).await;
        let received = unix_now();
        row["requested_at"] = json!(requested);
        row["requested_at_iso"] = json!(iso(requested));
        row["received_at"] = json!(received);
        row["received_at_iso"] = json!(iso(received));
        row["completed_at"] = json!(received);
        row["completed_at_iso"] = json!(iso(received));
        row["t"] = json!(received);
        row["t_iso"] = json!(iso(received));
        row["raw"] = Value::Null;
        row["raw_text"] = Value::Null;
        row["http_status"] = Value::Null;
        row["raw_value"] = Value::Null;
        row["reading"] = Value::Null;
        row["value"] = Value::Null;
        row["error"] = Value::Null;
        let answer = answer.and_then(|(status, text)| {
            row["http_status"] = json!(status);
            row["raw_text"] = json!(text);
            row["raw"] = serde_json::from_str(&text).unwrap_or(Value::Null);
            Device::parse_response(status, &text)
        });
        let result = match answer {
            Ok(raw) => {
                row["raw"] = raw.clone();
                match raw.get("value") {
                    Some(value) => {
                        let reading = interpret(dp, value);
                        row["raw_value"] = value.clone();
                        row["state"] = json!(match &reading { Reading::Value { .. } => "value", Reading::Missing { .. } => "missing", Reading::Invalid { .. } => "invalid" });
                        if let Reading::Value { value, .. } = &reading {
                            row["value"] = value.clone();
                        }
                        row["reading"] = serde_json::to_value(reading).expect("a reading is JSON");
                        Ok(())
                    }
                    None => Err(DeviceError::InvalidResponse { detail: "the answer has no field «value»".into() }),
                }
            }
            Err(error) => {
                if row["http_status"].is_null() {
                    row["received_at"] = Value::Null;
                    row["received_at_iso"] = Value::Null;
                }
                Err(error)
            }
        };
        if let Err(mut error) = result {
            failed += 1;
            let stop = error.stops_capture();
            if matches!(error, DeviceError::InvalidResponse { .. }) && row["raw"].is_null() {
                error = DeviceError::InvalidResponse { detail: "the response is not a JSON object with a value field; its unstructured text is omitted".into() };
            }
            let error = in_session(state, active, error);
            if error.status == StatusCode::UNAUTHORIZED {
                return Err(error);
            }
            row["state"] = json!("failed");
            row["error"] = serde_json::to_value(ErrorBody::from(error)).expect("an error is JSON");
            if stop {
                let mut reason = row["error"].clone();
                redact_device(&mut reason, active);
                stopped = Some(reason);
            }
        }
        redact_device(&mut row, active);
        observations.push(row);
        if let Some(job) = progress { job.advance(1); }
    }
    let finished = unix_now();
    let mut discovery = serde_json::to_value(discovery).expect("discovery is JSON");
    if let Some(units) = discovery.get_mut("units").and_then(Value::as_array_mut) {
        for unit in units {
            if let Some(config) = unit.get_mut("config").and_then(Value::as_object_mut) {
                if let Some(raw) = config.get_mut("raw") { redact_device(raw, active); }
                if let Some(label) = config.get_mut("label") { redact_device(label, active); }
            }
            if let Some(error) = unit.get_mut("error") { redact_device(error, active); }
        }
    }
    for key in ["heat_pump_reading", "heat_pump_error"] {
        if let Some(value) = discovery.get_mut(key) { redact_device(value, active); }
    }
    Ok(json!({
        "source": "fresh sequential device reads; individual response times, not a simultaneous snapshot",
        "time_reference": "request start and completion at this service; received_at is null when no HTTP response arrived; not device-side sensor timestamps",
        "raw_policy": DEVICE_RAW_POLICY,
        "capture_started_at": started, "capture_started_at_iso": iso(started),
        "discovery_finished_at": discovered, "discovery_finished_at_iso": iso(discovered),
        "capture_finished_at": finished, "capture_finished_at_iso": iso(finished),
        "device": device, "discovery": discovery, "observations": observations,
        "capture_state":if stopped.is_some() { "stopped" } else { "complete" },
        "attempted": attempted, "failed": failed, "all_attempted": stopped.is_none(), "stopped": stopped,
        "recorder_snapshot": recorder,
    }))
}

/// The earlier recorder round, copied before reading its age-reference clock.
pub fn current_value(state: &AppState, now: impl FnOnce() -> i64, operating: &Operating) -> Value {
    let snapshot = state.monitor.snapshot();
    let captured = now();
    let hold = operating.timing().hold();
    let age = snapshot.last_poll.map(|t| captured - t);
    let (round, reachable, observations) = match &snapshot.device {
        None => ("none", Value::Null, Vec::new()),
        Some(DeviceView::Failed { reachable }) => ("failed", json!(reachable), Vec::new()),
        Some(DeviceView::Read(readings)) => {
            let rows = readings
                .iter()
                .map(|(series, observation)| {
                    let mut entry = series_context(&series.key());
                    if let Value::Object(map) = &mut entry {
                        let (state, value) = match observation {
                            Observation::Value(v) => ("value", json!(Some(*v).filter(|v| v.is_finite()))),
                            Observation::Missing | Observation::Unconnected => ("missing", Value::Null),
                            Observation::Unavailable | Observation::Failed => ("failed", Value::Null),
                        };
                        map.insert("state".into(), json!(state));
                        map.insert("value".into(), value);
                        map.insert("t".into(), json!(snapshot.last_poll));
                        map.insert("t_iso".into(), json!(snapshot.last_poll.and_then(iso)));
                        map.insert("age_seconds".into(), json!(age));
                        map.insert("stale".into(), json!(age.is_some_and(|a| a > hold)));
                    }
                    entry
                })
                .collect();
            ("read", Value::Null, rows)
        }
    };
    let message = match round {
        "none" => "No round is available in the recorder snapshot. The observations list is empty.",
        "failed" => "The latest recorder round failed. No observations are included. last_successful_round gives the time of the last completed read.",
        _ => "",
    };
    json!({
        "source": "the last round of the recorder, held in memory; no request to the SmartGuard",
        "captured_at": captured,
        "captured_at_iso": iso(captured),
        "round": {
            "state": round,
            "message": message,
            "device_reachable": reachable,
            "last_successful_round": snapshot.last_poll,
            "last_successful_round_iso": snapshot.last_poll.and_then(iso),
            "age_seconds": age,
        },
        "observations": observations,
        "recorder": serde_json::to_value(&*state.recorder_status.lock().expect("status lock")).unwrap_or(Value::Null),
    })
}

/// A test hook, compiled only with the cargo feature `test-support`, which the build of the store
/// tests switches on and the product build does not have: the next export that reaches the point
/// after its snapshot sends on `.0` and waits for `.1`. A dropped sender releases the wait.
#[cfg(feature = "test-support")]
pub static SNAPSHOT_GATE: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>> = Mutex::new(None);

#[cfg(feature = "test-support")]
async fn gate_after_snapshot() {
    let gate = SNAPSHOT_GATE.lock().ok().and_then(|mut gate| gate.take());
    if let Some((reached, release)) = gate {
        let _ = reached.send(());
        let _ = release.await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn plan(
    mut snapshot: Option<&mut Snapshot>,
    state: &AppState,
    active: &Active,
    started: i64,
    requested: Selection,
    selection: Selection,
    refused: &[&str],
    browser: Value,
    current: Value,
) -> Result<Plan, ExportError> {
    let mut parts = Vec::new();
    if let Some(snapshot) = snapshot.as_deref_mut() {
        for table in &TABLES {
            let Some(area) = table.area else { continue };
            if !selection.has(area) {
                continue;
            }
            let filter = filter_of(table, &active.identity);
            let measure = measure(&mut snapshot.connection, snapshot.dialect, table, filter.as_ref()).await?;
            parts.push(Part { table, layout: Layout::new(table), filter, measure });
        }
    }
    // The snapshot exists and has read: a test can hold the export here to change the running
    // service before the effective values are derived.
    #[cfg(feature = "test-support")]
    gate_after_snapshot().await;
    // The values in effect come from the stored dialog values read inside the snapshot, with the
    // variables and defaults that do not change while the service runs, so the effective values
    // and the exported rows of operating_settings are one state. Without a database the values of
    // the running service are the only source, and they are the variables and defaults.
    let (operating, dialog) = match snapshot.as_deref_mut() {
        Some(snapshot) => dialog_in_effect(state, snapshot).await?,
        None => (state.operating(), state.dialog_values()),
    };
    let dialect = snapshot.as_deref().map(|s| s.dialect);
    let header = header(state, dialect, active, started, requested, refused, selection, &parts, &operating);
    let effective = if selection.config { effective_operating(state, &dialog) } else { Value::Null };
    Ok(Plan { selection, parts, header, operating, identity: active.identity.clone(), started, database: snapshot.is_some(), current, effective, browser })
}

/// The operating settings in effect according to the dialog values stored in this snapshot: the
/// stored values that still pass their checks with the variables, as the service applies them at
/// its start. With the dialog switched off only the variables and defaults apply.
async fn dialog_in_effect(state: &AppState, snapshot: &mut Snapshot) -> Result<(Operating, BTreeMap<String, String>), ExportError> {
    if !state.dialog_enabled() {
        let dialog = BTreeMap::new();
        let operating = crate::operating::resolve(&state.settings.variables, &dialog).unwrap_or_else(|_| state.operating());
        return Ok((operating, dialog));
    }
    let fail = |e| ExportError::database("the operating settings cannot be read".to_owned(), e);
    let rows = sqlx::query(AssertSqlSafe(snapshot.dialect.sql("SELECT name, setting_value FROM operating_settings")))
        .fetch_all(&mut *snapshot.connection)
        .await
        .map_err(fail)?;
    let mut stored = BTreeMap::new();
    for row in rows {
        stored.insert(row.try_get::<String, _>(0).map_err(fail)?, row.try_get::<String, _>(1).map_err(fail)?);
    }
    let (dialog, _dropped) = crate::operating::usable_dialog(&state.settings.variables, stored);
    let operating = crate::operating::resolve(&state.settings.variables, &dialog).unwrap_or_else(|_| state.operating());
    Ok((operating, dialog))
}

/// The operating settings as the settings dialog shows them: the value in effect and its source per
/// field. The fields are the safe operating settings; no address, secret or credential is among them.
fn effective_operating(state: &AppState, dialog: &BTreeMap<String, String>) -> Value {
    let fields: Vec<Value> = crate::operating::FIELDS
        .iter()
        .map(|field| {
            let (value, source) = crate::operating::effective(field, &state.settings.variables, dialog);
            json!({
                "name": field.name,
                "kind": field.kind,
                "default": field.default,
                "variable": state.settings.variables.get(field.name),
                "dialog": dialog.get(field.name),
                "value": value,
                "source": source,
            })
        })
        .collect();
    json!(fields)
}

/// The catalogue context of a series key, with the stored context of an unknown one.
fn series_context(key: &str) -> Value {
    let catalogue = Catalogue::embedded();
    match Series::parse(key).and_then(|s| catalogue.find(s.unit, s.id).map(|dp| (s, dp))) {
        Some((series, dp)) => json!({
            "series": key,
            "part": series.unit.key(),
            "datapoint": series.id,
            "catalogue_known": true,
            "name": dp.name,
            "type": dp.data_type,
            "unit": dp.unit,
            "scale": dp.scale,
            "min": dp.min,
            "max": dp.max,
            "options": dp.labels,
            "access": dp.access,
        }),
        None => json!({
            "series": key, "part": null, "datapoint": null, "catalogue_known": false, "name": null, "type": null, "unit": null,
            "scale": null, "min": null, "max": null, "options": null, "access": null,
        }),
    }
}

/// What the tables of an area name besides their rows: the series that occur and the consumers.
#[derive(Default)]
struct Derived {
    series: BTreeSet<String>,
    consumers: BTreeSet<String>,
}

impl Derived {
    fn see(&mut self, table: &str, cells: &[Cell]) {
        match (table, cells) {
            ("history_raw", [Cell::Text(series), ..]) | ("history_aggregate", [Cell::Text(series), ..]) => {
                self.series.insert(series.clone());
            }
            ("settings_history", [Cell::Text(unit), Cell::Int(datapoint), ..]) | ("change_log", [_, Cell::Text(unit), Cell::Int(datapoint), ..]) => {
                if Unit::parse(unit).is_some() {
                    self.series.insert(format!("{unit}/{datapoint}"));
                }
            }
            ("energy_quarter", [_, Cell::Text(consumer), ..]) => {
                self.consumers.insert(consumer.clone());
            }
            _ => {}
        }
    }

    fn series_rows(&self) -> Vec<Value> {
        self.series.iter().map(|key| series_context(key)).collect()
    }

    fn consumer_rows(&self) -> Vec<Value> {
        self.consumers.iter().map(|code| json!({ "consumer": code, "amount_unit": amount_unit(code), "known": amount_unit(code).is_some() })).collect()
    }
}

/// The CSV text of the header row of a table.
fn csv_header(part: &Part) -> Vec<u8> {
    let mut head = CSV_BOM.to_vec();
    head.extend_from_slice(part.layout.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(";").as_bytes());
    head.extend_from_slice(b"\r\n");
    head
}

/// A buffer the archive writer and the output share, so the bytes written so far can be passed on.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl io::Write for Shared {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("output buffer").extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The archive writer of the `zip` crate in its streaming mode, without the name of its stream type.
trait Archive: Send {
    fn start(&mut self, name: &str) -> Result<(), ExportError>;
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    fn finish(self: Box<Self>) -> Result<(), ExportError>;
}

struct Zipped<W: io::Write + io::Seek>(zip::ZipWriter<W>);

impl<W: io::Write + io::Seek + Send> Archive for Zipped<W> {
    /// Starts a file of the archive; the previous file ends with it. The files are stored without
    /// compression. A streamed entry carries its sizes in a data descriptor, and the large-file flag
    /// gives it the ZIP64 fields of the local header, since its size is not known at its start.
    fn start(&mut self, name: &str) -> Result<(), ExportError> {
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).large_file(true);
        self.0.start_file(name.to_owned(), options)?;
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.0.write_all(data)
    }

    fn finish(self: Box<Self>) -> Result<(), ExportError> {
        self.0.finish()?;
        Ok(())
    }
}

/// The output on its way to the download: the JSON file alone, or a ZIP archive with the JSON file
/// and the CSV files.
struct Sink {
    zip: Option<Box<dyn Archive>>,
    shared: Shared,
    sender: mpsc::Sender<Result<Bytes, io::Error>>,
    sent: u64,
    progress: Option<Arc<jobs::Job>>,
}

impl Sink {
    fn new(zip: bool, sender: mpsc::Sender<Result<Bytes, io::Error>>) -> Sink {
        let shared = Shared::default();
        let archive: Option<Box<dyn Archive>> = zip.then(|| Box::new(Zipped(zip::ZipWriter::new_stream(shared.clone()))) as Box<dyn Archive>);
        Sink { zip: archive, shared, sender, sent: 0, progress: None }
    }

    fn start(&mut self, name: &str) -> Result<(), ExportError> {
        match &mut self.zip {
            Some(zip) => zip.start(name),
            None => Ok(()),
        }
    }

    fn pending(&self) -> usize {
        self.shared.0.lock().expect("output buffer").len()
    }

    async fn flush(&mut self) -> Result<(), ExportError> {
        let chunk = std::mem::take(&mut *self.shared.0.lock().expect("output buffer"));
        if chunk.is_empty() {
            return Ok(());
        }
        self.sent += chunk.len() as u64;
        self.sender.send(Ok(Bytes::from(chunk))).await.map_err(|_| ExportError::cancelled())
    }

    async fn write(&mut self, data: &[u8]) -> Result<(), ExportError> {
        match &mut self.zip {
            Some(zip) => zip.write(data)?,
            None => self.shared.clone().write_all(data)?,
        }
        let pending = self.pending();
        PEAK_PENDING.fetch_max(pending, Ordering::Relaxed);
        if pending >= FLUSH_BYTES {
            self.flush().await?;
        }
        Ok(())
    }

    /// Ends the output: the central directory of the archive, and the last chunk. Only a finished
    /// export has them.
    async fn finish(&mut self) -> Result<(), ExportError> {
        if let Some(zip) = self.zip.take() {
            zip.finish()?;
        }
        self.flush().await
    }
}

/// Checks that a table delivered the rows the count in the snapshot named.
fn complete(part: &Part, written: i64, file: &str) -> Result<(), ExportError> {
    if written == part.measure.rows {
        return Ok(());
    }
    Err(ExportError::new(format!("{file} has {written} rows of {}, the snapshot counted {}", part.table.name, part.measure.rows)))
}

async fn json_table(snapshot: &mut Snapshot, plan: &Plan, part: &Part, sink: &mut Sink, derived: &mut Derived) -> Result<i64, ExportError> {
    let mut info = table_info(part, &plan.operating).to_string();
    info.pop();
    sink.write(format!("{}:{info},\"rows\":[", json!(part.table.name)).as_bytes()).await?;
    let mut pager = Pager::new(part);
    let mut written = 0i64;
    while !pager.finished() {
        pager
            .page(&mut snapshot.connection, snapshot.dialect, sink, |mut cells, line| {
                shape(part.table, &part.layout, &mut cells, &plan.identity);
                if written > 0 {
                    line.push(b',');
                }
                write_json_row(line, &part.layout.fields, &cells);
                derived.see(part.table.name, &cells);
                written += 1;
            })
            .await?;
    }
    complete(part, written, "the JSON file")?;
    sink.write(b"]}").await?;
    sink.flush().await?;
    Ok(written)
}

async fn stream(mut snapshot: Option<&mut Snapshot>, plan: &Plan, sink: &mut Sink) -> Result<(), ExportError> {
    let stem = file_stem(plan.started);
    sink.start(&format!("{stem}.json"))?;
    let head = format!("{{\"format\":{},\"schema_version\":{FORMAT_VERSION},\"header\":{}", json!(FORMAT), plan.header);
    sink.write(head.as_bytes()).await?;
    let mut written: BTreeMap<&str, i64> = BTreeMap::new();
    for area in Area::ALL.into_iter().filter(|a| plan.selection.has(*a)) {
        sink.write(format!(",{}:{{\"description\":{}", json!(area.code()), json!(area.note())).as_bytes()).await?;
        match area {
            Area::Current => {
                if let Value::Object(map) = &plan.current {
                    for (key, value) in map {
                        sink.write(format!(",{}:{value}", json!(key)).as_bytes()).await?;
                    }
                }
                sink.write(format!(",\"device_serial\":{}", plan.header["device_serial"]).as_bytes()).await?;
            }
            Area::Config => {
                sink.write(format!(",\"effective_operating\":{},\"browser_preferences\":{}", plan.effective, plan.browser).as_bytes()).await?;
            }
            _ => {}
        }
        if area == Area::Config && !plan.database {
            sink.write(b",\"stored\":\"no_database\"").await?;
        } else if area != Area::Current {
            sink.write(b",\"tables\":{").await?;
            let mut derived = Derived::default();
            for (n, part) in plan.parts_of(area).enumerate() {
                if n > 0 {
                    sink.write(b",").await?;
                }
                let snapshot = snapshot.as_deref_mut().expect("the tables are read from a snapshot");
                let rows = json_table(snapshot, plan, part, sink, &mut derived).await?;
                written.insert(part.table.name, rows);
            }
            sink.write(b"}").await?;
            if matches!(area, Area::Series | Area::Log) {
                sink.write(format!(",\"series_dictionary\":{}", json!(derived.series_rows())).as_bytes()).await?;
            }
            if area == Area::Series {
                sink.write(format!(",\"consumers\":{}", json!(derived.consumer_rows())).as_bytes()).await?;
            }
        }
        sink.write(b"}").await?;
    }
    // the last member: a file that has it is complete
    sink.write(format!(",\"integrity\":{{\"complete\":true,\"rows\":{}}}}}", json!(written)).as_bytes()).await?;
    sink.flush().await?;

    if plan.selection.zip() {
        for part in plan.parts_of(Area::Series) {
            let file = format!("{}.csv", part.table.name);
            sink.start(&file)?;
            sink.write(&csv_header(part)).await?;
            let mut pager = Pager::new(part);
            let mut rows = 0i64;
            let snapshot = snapshot.as_deref_mut().expect("the tables are read from a snapshot");
            while !pager.finished() {
                pager
                    .page(&mut snapshot.connection, snapshot.dialect, sink, |mut cells, line| {
                        shape(part.table, &part.layout, &mut cells, &plan.identity);
                        write_csv_row(line, &part.layout.fields, &cells);
                        rows += 1;
                    })
                    .await?;
            }
            complete(part, rows, &file)?;
            sink.flush().await?;
        }
    }
    sink.finish().await
}

type Chunks = mpsc::Sender<Result<Bytes, io::Error>>;

/// What the handler needs to answer: the name of the file and whether it is an archive.
struct Started {
    file: String,
    zip: bool,
}

async fn run(state: Arc<AppState>, active: Active, selection: Selection, _permit: OwnedSemaphorePermit, chunks: Chunks, ready: oneshot::Sender<Result<Started, ApiError>>, browser: Value, progress: Option<Arc<jobs::Job>>) {
    let started = unix_now();
    let requested = selection;
    let current = if selection.current {
        tokio::select! {
            biased;
            _ = chunks.closed() => return,
            current = capture_current(&state, &active, progress.as_deref()) => match current {
                Ok(current) => current,
                Err(error) => { let _ = ready.send(Err(error)); return; }
            },
        }
    } else { Value::Null };
    if let Some(job) = &progress { job.phase("database", None); }
    let (selection, refused) = match (state.store.as_ref(), selection.without_database()) {
        (Some(_), _) => (selection, Vec::new()),
        (None, Ok(served)) => served,
        (None, Err(error)) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    // Any selected device capture has finished. Current readings alone need no database snapshot,
    // so a database outage does not block their download.
    let mut snapshot = match state.store.as_ref().filter(|_| selection.reads_database()) {
        Some(store) => match Snapshot::open(store).await {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                tracing::error!(%error, "the export cannot start");
                let _ = ready.send(Err(error.api()));
                return;
            }
        },
        None => None,
    };
    let plan = match plan(snapshot.as_mut(), &state, &active, started, requested, selection, &refused, browser, current).await {
        Ok(plan) => plan,
        Err(error) => {
            tracing::error!(%error, "the export cannot start");
            if let Some(snapshot) = snapshot {
                snapshot.close().await;
            }
            let _ = ready.send(Err(error.api()));
            return;
        }
    };
    let stem = file_stem(started);
    let file = if selection.zip() { format!("{stem}.zip") } else { format!("{stem}.json") };
    if ready.send(Ok(Started { file, zip: selection.zip() })).is_err() {
        if let Some(snapshot) = snapshot {
            snapshot.close().await;
        }
        return;
    }
    let rows: i64 = plan.parts.iter().map(|p| p.measure.rows).sum();
    let mut sink = Sink::new(selection.zip(), chunks.clone());
    if let Some(job) = &progress {
        let csv_rows = if selection.zip() { plan.parts_of(Area::Series).map(|part| part.measure.rows).sum() } else { 0 };
        job.phase("writing", Some((rows + csv_rows) as u64));
    }
    sink.progress = progress;
    let outcome = stream(snapshot.as_mut(), &plan, &mut sink).await;
    if let Some(snapshot) = snapshot {
        snapshot.close().await;
    }
    match outcome {
        Ok(()) => tracing::info!(rows, bytes = sink.sent, seconds = unix_now() - started, areas = ?selection.codes(), "the export is complete"),
        Err(error) if error.cancelled => tracing::info!(bytes = sink.sent, "the export was cancelled: the download was closed"),
        Err(error) => {
            // the body ends with an error: the connection breaks off, the JSON is cut off or the archive has no central directory
            tracing::error!(%error, bytes = sink.sent, "the export failed; the download is incomplete");
            let _ = chunks.send(Err(io::Error::other(error.message))).await;
        }
    }
}

/// The body of the download: the chunks of the output as the export task produces them. An error
/// item ends the response without its last chunk, so the client sees a broken download.
struct ChannelBody(mpsc::Receiver<Result<Bytes, io::Error>>);

impl http_body::Body for ChannelBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<http_body::Frame<Bytes>, io::Error>>> {
        self.get_mut().0.poll_recv(cx).map(|item| item.map(|chunk| chunk.map(http_body::Frame::data)))
    }
}

#[derive(Deserialize)]
pub struct ExportQuery {
    areas: Option<String>,
    csv: Option<String>,
}

impl ExportQuery {
    fn selection(&self) -> Result<Selection, ApiError> {
        Selection::parse(self.areas.as_deref(), self.csv.as_deref())
    }
}

/// Form fields for the export selection and optional browser settings, sent in the request body.
/// `csrf` carries the session token because native forms cannot set the CSRF header.
#[derive(Deserialize)]
pub struct ExportForm {
    areas: Option<String>,
    csv: Option<String>,
    /// The last job this tab saw before requesting a replacement.
    previous: Option<String>,
    /// The settings this browser keeps, as JSON text: `{"language": …, "view": {"level": …, "layout": …}}`.
    prefs: Option<String>,
    csrf: Option<String>,
}

impl ExportForm {
    fn selection(&self) -> Result<Selection, ApiError> {
        Selection::parse(self.areas.as_deref(), self.csv.as_deref())
    }
}

fn too_large(limit: usize) -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "export_too_large",
        format!("the request is larger than the limit of {limit} bytes; raise EXPORT_MAX_BODY_BYTES"),
        json!({ "max": limit }),
    )
}

/// Reads and decodes an export form within the configured request-body limit.
async fn read_form(state: &AppState, request: axum::extract::Request) -> Result<(HeaderMap, ExportForm), ApiError> {
    use axum::extract::FromRequest;
    let limit = state.settings.export_body_limit;
    let (parts, body) = request.into_parts();
    if parts.headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| n > limit) {
        return Err(too_large(limit));
    }
    let bytes = axum::body::to_bytes(body, limit).await.map_err(|e| {
        if e.to_string().contains("length limit") { too_large(limit) } else { ApiError::bad_request(format!("the body of the request cannot be read: {e}")) }
    })?;
    let headers = parts.headers.clone();
    let Form(form) = Form::<ExportForm>::from_request(axum::extract::Request::from_parts(parts, Body::from(bytes)), &())
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok((headers, form))
}

/// Requires a valid session and rejects cross-site POST requests before reading their bodies.
fn post_headers(state: &AppState, headers: &HeaderMap) -> Result<Active, ApiError> {
    let active = session(state, headers)?;
    if headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) == Some("cross-site") {
        return Err(ApiError::csrf());
    }
    Ok(active)
}

/// Verifies the form token with the same constant-time comparison used for CSRF headers.
fn post_token(active: &Active, form: &ExportForm) -> Result<(), ApiError> {
    let sent = form.csrf.as_deref().unwrap_or_default();
    if crate::app::constant_time_equal(sent.as_bytes(), active.csrf.as_bytes()) { Ok(()) } else { Err(ApiError::csrf()) }
}

fn bad_preferences(reason: impl Into<String>) -> ApiError {
    let reason = reason.into();
    ApiError::new(StatusCode::BAD_REQUEST, "export_bad_preferences", format!("the settings of the browser are refused: {reason}"), json!({ "detail": reason }))
}

/// Validates optional browser settings: supported language and level codes, and a JSON-object
/// layout with no separate export-size limit. Unknown keys and invalid values are rejected.
/// Missing browser settings produce source `not_provided`; optional null fields remain null.
pub fn browser_preferences(prefs: Option<&str>) -> Result<Value, ApiError> {
    let Some(text) = prefs else { return Ok(json!({ "source": "not_provided" })) };
    let Ok(Value::Object(given)) = serde_json::from_str::<Value>(text) else { return Err(bad_preferences("not a JSON object")) };
    if let Some(key) = given.keys().find(|k| !["language", "view"].contains(&k.as_str())) {
        return Err(bad_preferences(format!("unknown key {}", serde_json::to_string(key).unwrap_or_default())));
    }
    let language = match given.get("language") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(code)) if i18n::Lang::ALL.iter().any(|l| l.code() == code) => json!(code),
        Some(_) => return Err(bad_preferences("language is none of the offered languages")),
    };
    let view = match given.get("view") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Object(view)) => {
            if let Some(key) = view.keys().find(|k| !["level", "layout"].contains(&k.as_str())) {
                return Err(bad_preferences(format!("unknown key {} in view", serde_json::to_string(key).unwrap_or_default())));
            }
            let level = match view.get("level") {
                None | Some(Value::Null) => Value::Null,
                Some(Value::String(code)) => match catalogue::levels::Level::parse(code) {
                    Some(level) => json!(level.code()),
                    None => return Err(bad_preferences("level is none of beginner, standard and expert")),
                },
                Some(_) => return Err(bad_preferences("level is no text")),
            };
            let layout = match view.get("layout") {
                None | Some(Value::Null) => Value::Null,
                Some(layout) => {
                    // the type and structure of an overview, without the size limit of the stored views: a view that this browser keeps has none
                    let layout = crate::view_api::without_obsolete_energy_sources(layout.clone());
                    crate::view_api::layout_shape(&layout).map_err(|e| bad_preferences(e.message))?;
                    layout
                }
            };
            json!({ "level": level, "layout": layout })
        }
        Some(_) => return Err(bad_preferences("view is no object")),
    };
    Ok(json!({ "source": "browser", "language": language, "view": view }))
}

/// Whether the export can start: a session, a valid choice, a database that answers, and no other export running.
/// The GET route carries no settings of a browser.
pub async fn check(State(state): State<Arc<AppState>>, headers: HeaderMap, Query(query): Query<ExportQuery>) -> Result<Answer<Value>, ApiError> {
    session(&state, &headers)?;
    let selection = query.selection()?;
    check_with(&state, selection).await
}

/// The same check as a POST with the body that the download will send, so the choice and the
/// settings of the browser that are checked are the ones that are sent.
pub async fn check_post(State(state): State<Arc<AppState>>, request: axum::extract::Request) -> Result<Answer<Value>, ApiError> {
    let active = post_headers(&state, request.headers())?;
    let (_, form) = read_form(&state, request).await?;
    post_token(&active, &form)?;
    let selection = form.selection()?;
    browser_preferences(form.prefs.as_deref())?;
    check_with(&state, selection).await
}

async fn check_with(state: &AppState, selection: Selection) -> Result<Answer<Value>, ApiError> {
    let (served, refused) = match &state.store {
        Some(_) => (selection, Vec::new()),
        None => selection.without_database()?,
    };
    if state.export_slots.available_permits() == 0 {
        return Err(busy());
    }
    if let Some(store) = state.store.as_ref().filter(|_| served.reads_database()) {
        let snapshot = Snapshot::open(store).await.map_err(|e| e.api())?;
        snapshot.close().await;
    }
    let stem = file_stem(unix_now());
    Ok(Answer(json!({ "available": true, "file": if served.zip() { format!("{stem}.zip") } else { format!("{stem}.json") }, "refused": refused })))
}

/// The export of the chosen areas: one JSON file, or the ZIP archive of the time series with their
/// CSV files, written while the database is read. The GET route carries no settings of a browser:
/// `config.browser_preferences` says `not_provided`.
pub async fn download(State(state): State<Arc<AppState>>, headers: HeaderMap, Query(query): Query<ExportQuery>) -> Result<Response, ApiError> {
    let active = session(&state, &headers)?;
    let selection = query.selection()?;
    download_with(state, active, selection, browser_preferences(None)?).await
}

/// The download of the page: a POST of a native form with the choice and the settings of the
/// browser, answered as an attachment that the browser streams to its file.
pub async fn download_post(State(state): State<Arc<AppState>>, request: axum::extract::Request) -> Result<Response, ApiError> {
    let active = post_headers(&state, request.headers())?;
    let (_, form) = read_form(&state, request).await?;
    post_token(&active, &form)?;
    let selection = form.selection()?;
    let browser = browser_preferences(form.prefs.as_deref())?;
    download_with(state, active, selection, browser).await
}

async fn download_with(state: Arc<AppState>, active: Active, selection: Selection, browser: Value) -> Result<Response, ApiError> {
    if state.store.is_none() {
        selection.without_database()?;
    }
    let permit = state.export_slots.clone().try_acquire_owned().map_err(|_| busy())?;
    let (chunks, receiver) = mpsc::channel(CHANNEL_CHUNKS);
    let (ready_sender, ready) = oneshot::channel();
    tokio::spawn(run(state.clone(), active, selection, permit, chunks, ready_sender, browser, None));
    let started = ready.await.map_err(|_| ApiError::internal("the export ended before it started"))??;
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", started.file)).expect("the file name is ASCII");
    let content_type = HeaderValue::from_static(if started.zip { "application/zip" } else { "application/json" });
    Ok((StatusCode::OK, [(header::CONTENT_TYPE, content_type), (header::CONTENT_DISPOSITION, disposition)], Body::new(ChannelBody(receiver))).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{CHANGE_LOG_ADDED_COLUMNS, create_statements};

    /// The name and the columns of a `CREATE TABLE` statement.
    fn columns_of(create: &str) -> (String, Vec<String>) {
        let open = create.find('(').expect("a column list");
        let name = create["CREATE TABLE IF NOT EXISTS ".len()..open].trim().to_owned();
        let inner = &create[open + 1..create.rfind(')').expect("a closing bracket")];
        let mut parts = vec![String::new()];
        let mut depth = 0;
        for c in inner.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(String::new());
                    continue;
                }
                _ => {}
            }
            parts.last_mut().unwrap().push(c);
        }
        let columns = parts.iter().map(|p| p.trim()).filter(|p| !p.starts_with("PRIMARY KEY")).map(|p| p.split_whitespace().next().unwrap().to_owned()).collect();
        (name, columns)
    }

    #[test]
    fn every_column_of_the_schema_has_a_decision_and_every_decision_a_column() {
        let mut schema: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for create in create_statements() {
            let (name, columns) = columns_of(create);
            schema.insert(name, columns.into_iter().collect());
        }
        schema.get_mut("change_log").unwrap().extend(CHANGE_LOG_ADDED_COLUMNS.iter().map(|c| (*c).to_owned()));
        schema.get_mut("history_aggregate").unwrap().insert("coverage_runs".to_owned());
        let decided: BTreeMap<String, BTreeSet<String>> = TABLES.iter().map(|t| (t.name.to_owned(), t.columns.iter().map(|c| c.name.to_owned()).collect())).collect();
        for (table, columns) in &schema {
            let known = decided.get(table).unwrap_or_else(|| panic!("the table {table} has no decision in TABLES"));
            assert_eq!(columns.difference(known).collect::<Vec<_>>(), Vec::<&String>::new(), "columns of {table} without a decision: decide Export, Helper or Exclude");
            assert_eq!(known.difference(columns).collect::<Vec<_>>(), Vec::<&String>::new(), "TABLES names columns {table} does not have");
        }
        assert_eq!(schema.keys().collect::<Vec<_>>(), decided.keys().collect::<Vec<_>>(), "the tables of the schema and of TABLES");
    }

    #[test]
    fn the_four_areas_hold_the_tables_the_user_story_names() {
        let of = |area: Area| TABLES.iter().filter(|t| t.area == Some(area)).map(|t| t.name).collect::<Vec<_>>();
        assert_eq!(of(Area::Current), Vec::<&str>::new(), "the fresh current readings have no database table of their own");
        assert_eq!(of(Area::Series), vec!["history_raw", "history_aggregate", "history_meta", "recorder_timing", "energy_quarter", "energy_pause", "energy_model_topology"]);
        assert_eq!(of(Area::Log), vec!["settings_history", "change_log"]);
        assert_eq!(of(Area::Config), vec!["operating_settings", "energy_settings", "user_view"]);
        let none: Vec<&str> = TABLES.iter().filter(|t| t.area.is_none()).map(|t| t.name).collect();
        assert_eq!(none, vec!["recorder_login"], "the credential table is excluded completely");
        assert!(TABLES.iter().find(|t| t.name == "recorder_login").unwrap().columns.iter().all(|c| c.decision == Decision::Exclude), "with every column, the user name too");
    }

    #[test]
    fn what_may_hold_a_secret_is_excluded_and_nothing_secret_sounding_is_exported() {
        for table in &TABLES {
            for column in table.columns.iter().filter(|c| c.decision == Decision::Export) {
                for word in ["password", "secret", "token", "hash", "sealed", "key_", "private"] {
                    assert!(!column.name.contains(word), "{}.{} is exported and sounds like a secret", table.name, column.name);
                }
            }
        }
    }

    #[test]
    fn every_key_column_is_read_and_every_exported_table_exports_something() {
        for table in TABLES.iter().filter(|t| t.area.is_some()) {
            let layout = Layout::new(table);
            assert!(!layout.fields.is_empty(), "{}", table.name);
            assert_eq!(layout.keys.len(), if table.own_rows.is_some() { 0 } else { table.key.len() }, "{}", table.name);
            for key in table.key {
                let column = table.columns.iter().find(|c| c.name == *key).unwrap_or_else(|| panic!("{} has no key column {key}", table.name));
                assert!(matches!(column.kind, Kind::Text | Kind::Int | Kind::Time), "{}.{key} pages by value", table.name);
                assert!(column.kind != Kind::Name, "{}.{key} is decoded after paging", table.name);
            }
        }
        assert_eq!(TABLES.iter().filter(|t| t.own_rows.is_some()).map(|t| t.name).collect::<Vec<_>>(), vec!["user_view"]);
    }

    #[test]
    fn the_column_descriptions_say_what_the_sources_say() {
        let note = |table: &str, column: &str| TABLES.iter().find(|t| t.name == table).unwrap().columns.iter().find(|c| c.name == column).unwrap().note;
        assert_eq!(note("history_raw", "t"), "Time of the stored sample. Its validity depends on the recorder_timing periods and the next observation; a gap can end validity before the next stored sample.");
        assert_eq!(note("history_aggregate", "n"), "Number of stored non-null samples in this bucket. Zero can mean a held earlier value or no usable value; inspect vmin, vavg and vmax.");
        assert_eq!(note("energy_quarter", "covered"), "Seconds of the bucket covered by known input values: power for heat-pump consumers, switching state for electric heating elements.");
        for table in &TABLES {
            for column in table.columns {
                assert!(!column.note.contains("until the next stored sample"), "{}.{} claims a value always holds until the next sample", table.name, column.name);
            }
        }
    }

    #[test]
    fn the_choice_of_areas_and_files_is_checked() {
        let parsed = |areas: &str, csv: &str| Selection::parse(Some(areas), Some(csv).filter(|c| !c.is_empty()));
        let code = |result: Result<Selection, ApiError>| result.unwrap_err().code;
        assert_eq!(code(Selection::parse(None, None)), "export_empty_selection");
        assert_eq!(code(parsed("", "")), "export_empty_selection");
        assert_eq!(code(parsed(",", "")), "export_empty_selection");
        assert_eq!(code(parsed("everything", "")), "export_unknown_area");
        assert_eq!(code(parsed("current", "1")), "export_csv_needs_series");
        assert_eq!(code(parsed("log,config", "true")), "export_csv_needs_series");
        assert_eq!(parsed("current", "0").unwrap(), Selection { current: true, ..Selection::default() });
        let all = parsed("current,series,log,config", "1").unwrap();
        assert_eq!(all, Selection { current: true, series: true, log: true, config: true, csv: true });
        assert!(all.zip());
        for single in ["current", "series", "log", "config", "current,config", "series,log,config"] {
            assert!(!parsed(single, "").unwrap().zip(), "{single} is one JSON file");
        }
        assert!(parsed("series", "1").unwrap().zip(), "the only archive: time series with CSV");
        assert_eq!(parsed(" series , log ", "").unwrap().codes(), vec!["series", "log"]);
        assert!(Selection::parse(Some("series"), Some("maybe")).is_err());
        // without a database only the areas that need none are served, and CSV goes with the time series
        let (served, refused) = parsed("current,series,log,config", "1").unwrap().without_database().unwrap();
        assert_eq!(served, Selection { current: true, config: true, ..Selection::default() });
        assert_eq!(refused, vec!["series", "log"]);
        assert_eq!(parsed("config", "").unwrap().without_database().unwrap().1, Vec::<&str>::new());
        assert_eq!(parsed("current", "").unwrap().without_database().unwrap().0, Selection { current: true, ..Selection::default() });
        for needs_one in ["series", "log", "series,log"] {
            assert_eq!(parsed(needs_one, "").unwrap().without_database().unwrap_err().code, "export_no_database", "{needs_one}");
        }
    }

    #[test]
    fn times_are_iso_8601_with_the_offset() {
        assert_eq!(iso(0).as_deref(), Some("1970-01-01T00:00:00+00:00"));
        assert_eq!(iso(1_796_122_460).as_deref(), Some("2026-12-01T10:54:20+00:00"));
        assert_eq!(iso(951_782_400).as_deref(), Some("2000-02-29T00:00:00+00:00"), "a leap day");
        assert_eq!(iso(253_402_300_799).as_deref(), Some("9999-12-31T23:59:59+00:00"));
        assert_eq!(iso(-1).as_deref(), Some("1969-12-31T23:59:59+00:00"));
        assert_eq!(iso(253_402_300_800), None, "past the year 9999 no text is made up");
        assert_eq!(iso(i64::MIN), None);
        assert_eq!(file_stem(1_796_122_460), "meiertobler-export-2026-12-01-105420");
    }

    fn row(fields: &[Field], cells: &[Cell]) -> String {
        let mut out = Vec::new();
        write_csv_row(&mut out, fields, cells);
        String::from_utf8(out).unwrap()
    }

    fn fields(kinds: &[Kind]) -> Vec<Field> {
        kinds.iter().enumerate().map(|(index, kind)| Field { name: format!("c{index}"), kind: *kind, index, iso: false, amount_unit: false }).collect()
    }

    #[test]
    fn csv_quotes_what_needs_it_and_writes_numbers_with_a_decimal_point() {
        let f = fields(&[Kind::Text, Kind::Text, Kind::Text, Kind::Float, Kind::Int, Kind::Text]);
        let cells = [
            Cell::Text("plain".into()),
            Cell::Text("a;b \"quoted\"".into()),
            Cell::Text("line\r\nbreak".into()),
            Cell::Float(21.5),
            Cell::Int(-3),
            Cell::Null,
        ];
        assert_eq!(row(&f, &cells), "plain;\"a;b \"\"quoted\"\"\";\"line\r\nbreak\";21.5;-3;\r\n");
        assert_eq!(row(&fields(&[Kind::Float, Kind::Float]), &[Cell::Float(0.1), Cell::Float(-273.15)]), "0.1;-273.15\r\n");
        assert_eq!(row(&fields(&[Kind::Text]), &[Cell::Text("ä € 日本".into())]), "ä € 日本\r\n");
    }

    #[test]
    fn csv_marks_a_text_that_a_spreadsheet_would_read_as_a_formula() {
        let text = fields(&[Kind::Text]);
        for formula in ["=1+1", "+1", "-1+2", "@SUM(A1)", "\tcmd", "\rcmd"] {
            let written = row(&text, &[Cell::Text(formula.into())]);
            assert!(written.starts_with("\"'"), "{formula:?} is guarded: {written:?}");
        }
        assert_eq!(row(&text, &[Cell::Text("settings".into())]), "settings\r\n");
        let names = fields(&[Kind::Name]);
        assert!(row(&names, &[Cell::Text("=cmd".into())]).starts_with("\"'"), "a user name is guarded too");
        assert_eq!(row(&fields(&[Kind::Json]), &[Cell::Text("-3.5".into())]), "-3.5\r\n");
        assert_eq!(row(&fields(&[Kind::Float]), &[Cell::Float(-3.5)]), "-3.5\r\n");
    }

    #[test]
    fn a_time_column_is_followed_by_its_iso_text_in_both_formats() {
        let layout = Layout::new(&TABLES[0]);
        assert_eq!(layout.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["series", "t", "t_iso", "v"]);
        let cells = [Cell::Text("controller/1115".into()), Cell::Int(1_796_122_460), Cell::Null];
        assert_eq!(row(&layout.fields, &cells), "controller/1115;1796122460;2026-12-01T10:54:20+00:00;\r\n", "a missing reading is an empty field");
        let mut json = Vec::new();
        write_json_row(&mut json, &layout.fields, &cells);
        assert_eq!(String::from_utf8(json).unwrap(), "[\"controller/1115\",1796122460,\"2026-12-01T10:54:20+00:00\",null]");
    }

    #[test]
    fn every_energy_row_names_the_unit_of_its_amount() {
        let layout = Layout::new(TABLES.iter().find(|t| t.name == "energy_quarter").unwrap());
        assert_eq!(layout.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["bucket", "bucket_iso", "consumer", "amount", "amount_unit", "covered"]);
        for (consumer, unit) in [("heating@3", "kWh"), ("cooling@5", "kWh"), ("circuit_1_1", "kWh"), ("hot_water", "kWh"), ("other", "kWh"), ("pump_total", "kWh"), ("pump_total@0", "kWh"), ("pump_total@9", "kWh"), ("heater_hot_water", "h"), ("heater_buffer", "h")] {
            let cells = [Cell::Int(900), Cell::Text(consumer.into()), Cell::Float(0.25), Cell::Int(900)];
            assert_eq!(row(&layout.fields, &cells), format!("900;1970-01-01T00:15:00+00:00;{consumer};0.25;{unit};900\r\n"));
            let mut json = Vec::new();
            write_json_row(&mut json, &layout.fields, &cells);
            let parsed: Value = serde_json::from_slice(&json).unwrap();
            assert_eq!(parsed[4], json!(unit));
        }
        let unknown = [Cell::Int(900), Cell::Text("future_consumer".into()), Cell::Float(1.0), Cell::Int(900)];
        assert_eq!(row(&layout.fields, &unknown), "900;1970-01-01T00:15:00+00:00;future_consumer;1;;900\r\n", "an unknown consumer keeps its code and has no unit");
        let mut json = Vec::new();
        write_json_row(&mut json, &layout.fields, &unknown);
        assert_eq!(serde_json::from_slice::<Value>(&json).unwrap()[4], Value::Null);
    }

    #[test]
    fn json_keeps_the_stored_value_exact() {
        let f = fields(&[Kind::Json, Kind::Json, Kind::Float, Kind::Float, Kind::Text]);
        let cells = [
            Cell::Text("{\"hidden\":[\"outdoor\"]}".into()),
            Cell::Text("not json".into()),
            Cell::Float(f64::NAN),
            Cell::Float(0.30000000000000004),
            Cell::Text("a\"b\nc\u{1}".into()),
        ];
        let mut out = Vec::new();
        write_json_row(&mut out, &f, &cells);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed[0], json!({ "hidden": ["outdoor"] }));
        assert_eq!(parsed[1], json!({ "unparsed": "not json" }), "text that is no JSON is not mistaken for a value");
        assert_eq!(parsed[2], json!("NaN"));
        assert_eq!(parsed[3], json!(0.30000000000000004));
        assert_eq!(parsed[4], json!("a\"b\nc\u{1}"));
    }

    fn change_table() -> &'static Table {
        TABLES.iter().find(|t| t.name == "change_log").unwrap()
    }

    fn change_layout() -> Layout {
        Layout::new(change_table())
    }

    fn change_cells(layout: &Layout, username: &str, encoding: Option<&str>, identity: Option<&str>, items: Option<&str>) -> Vec<Cell> {
        layout
            .selected
            .iter()
            .map(|c| match c.name {
                "username" => Cell::Text(username.into()),
                "username_encoding" => encoding.map_or(Cell::Null, |e| Cell::Text(e.into())),
                "actor_identity" => identity.map_or(Cell::Null, |i| Cell::Text(i.into())),
                "items" => items.map_or(Cell::Null, |i| Cell::Text(i.into())),
                "change_id" => Cell::Text("1".into()),
                "unit" | "origin" => Cell::Text("settings".into()),
                "datapoint" | "changed_at" => Cell::Int(1),
                "new_reading" => Cell::Text("null".into()),
                _ => Cell::Null,
            })
            .collect()
    }

    const LAYOUT_ITEMS: &str = "[{\"part\":\"view\",\"setting\":\"layout\",\"old\":null,\"new\":{\"hidden\":[\"grid\"]},\"secret\":false},{\"part\":\"view\",\"setting\":\"level\",\"old\":\"standard\",\"new\":\"expert\",\"secret\":false}]";

    #[test]
    fn the_names_are_decoded_as_the_change_log_of_the_interface_reads_them() {
        let layout = change_layout();
        let table = change_table();
        let mut json_row = change_cells(&layout, "\"Anna \\\"A\\\" Muster\"", Some("json"), Some("\"oidc:f3a1\""), None);
        shape(table, &layout, &mut json_row, "oidc:f3a1");
        assert_eq!(json_row[layout.position("username").unwrap()], Cell::Text("Anna \"A\" Muster".into()));
        assert_eq!(json_row[layout.position("actor_identity").unwrap()], Cell::Text("oidc:f3a1".into()));
        let mut old_row = change_cells(&layout, "\"quoted\"", None, None, None);
        shape(table, &layout, &mut old_row, "device:x");
        assert_eq!(old_row[layout.position("username").unwrap()], Cell::Text("\"quoted\"".into()));
    }

    fn projected(identity_cell: Option<&str>, items: &str) -> String {
        let layout = change_layout();
        let mut cells = change_cells(&layout, "\"anna\"", Some("json"), identity_cell, Some(items));
        shape(change_table(), &layout, &mut cells, "device:marc");
        cells[layout.position("items").unwrap()].text().unwrap().to_owned()
    }

    #[test]
    fn the_overview_of_another_user_is_hidden_and_his_own_stays() {
        let foreign = projected(Some("\"oidc:anna\""), LAYOUT_ITEMS);
        assert!(!foreign.contains("grid"), "the arrangement of another user does not leave: {foreign}");
        assert!(foreign.contains("\"expert\""), "his level change stays readable: {foreign}");
        assert!(foreign.contains("\"secret\":true"), "the mark that it changed stays: {foreign}");
        let own = projected(Some("\"device:marc\""), LAYOUT_ITEMS);
        assert_eq!(own, LAYOUT_ITEMS, "the user reads his own arrangement, unchanged");
        let public = "[{\"part\":\"service\",\"setting\":\"HISTORY_MAX_POINTS\",\"old\":\"1000\",\"new\":\"600\",\"secret\":false}]";
        assert_eq!(projected(Some("\"oidc:anna\""), public), public, "a readable public item of another user stays");
    }

    #[test]
    fn the_settings_of_the_browser_are_checked_strictly_and_never_invented() {
        // no parameter: nothing is invented
        assert_eq!(browser_preferences(None).unwrap(), json!({ "source": "not_provided" }));
        // the language alone, the language with the view, the view without a level
        assert_eq!(browser_preferences(Some("{\"language\":\"fr\"}")).unwrap(), json!({ "source": "browser", "language": "fr", "view": null }));
        let full = "{\"language\":\"it\",\"view\":{\"level\":\"expert\",\"layout\":{\"hidden\":[\"grid\"]}}}";
        assert_eq!(
            browser_preferences(Some(full)).unwrap(),
            json!({ "source": "browser", "language": "it", "view": { "level": "expert", "layout": { "hidden": ["grid"] } } })
        );
        assert_eq!(
            browser_preferences(Some("{\"view\":{\"layout\":{}}}")).unwrap(),
            json!({ "source": "browser", "language": null, "view": { "level": null, "layout": {} } })
        );
        assert_eq!(browser_preferences(Some("{}")).unwrap(), json!({ "source": "browser", "language": null, "view": null }));
        // everything else is refused with its code and exported nowhere
        // a view this browser keeps has no byte limit: one far over the 65000 bytes of a stored view is accepted whole
        let large = format!("{{\"view\":{{\"layout\":{{\"x\":\"{}\"}}}}}}", "y".repeat(crate::view_api::MAX_LAYOUT_BYTES * 3));
        let accepted = browser_preferences(Some(&large)).unwrap();
        assert_eq!(accepted["view"]["layout"]["x"].as_str().map(str::len), Some(crate::view_api::MAX_LAYOUT_BYTES * 3));
        for bad in [
            "",
            "not json",
            "[]",
            "\"de\"",
            "{\"language\":\"xx\"}",
            "{\"language\":\"DE\"}",
            "{\"language\":5}",
            "{\"token\":\"secret\"}",
            "{\"view\":[]}",
            "{\"view\":\"expert\"}",
            "{\"view\":{\"level\":\"god\"}}",
            "{\"view\":{\"level\":3}}",
            "{\"view\":{\"level\":\"expert\",\"layout\":[]}}",
            "{\"view\":{\"level\":\"expert\",\"layout\":\"text\"}}",
            "{\"view\":{\"layout\":{},\"password\":\"x\"}}",
        ] {
            let error = browser_preferences(Some(bad)).unwrap_err();
            assert_eq!((error.status, error.code), (StatusCode::BAD_REQUEST, "export_bad_preferences"), "{}", &bad[..bad.len().min(60)]);
        }
    }

    #[test]
    fn only_the_current_readings_need_no_database_connection() {
        let reads = |areas: &str| Selection::parse(Some(areas), None).unwrap().reads_database();
        assert!(!reads("current"));
        for areas in ["series", "log", "config", "current,config", "current,series", "current,log"] {
            assert!(reads(areas), "{areas}");
        }
    }

    #[test]
    fn a_stored_owner_that_is_no_json_text_is_no_proof_of_ownership_even_when_its_raw_text_equals_the_caller() {
        // the owner is stored without its JSON quotes: its raw text equals the identity of the caller
        let raw = projected(Some("device:marc"), LAYOUT_ITEMS);
        assert!(!raw.contains("grid"), "a broken owner passed as the own one: {raw}");
        assert!(raw.contains("\"secret\":true"), "{raw}");
        assert_eq!(projected(Some("device:marc"), "{\"x\":\"PRIVATEMARK\"}"), UNREADABLE_ITEMS);
        // a JSON string that is not a string at all proves nothing either
        assert!(!projected(Some("[\"device:marc\"]"), LAYOUT_ITEMS).contains("grid"));
        // a proven own owner stays visible
        assert_eq!(projected(Some("\"device:marc\""), LAYOUT_ITEMS), LAYOUT_ITEMS);
        // the output still reads the legacy text of the broken owner
        let layout = change_layout();
        let mut cells = change_cells(&layout, "\"anna\"", Some("json"), Some("device:marc"), Some(LAYOUT_ITEMS));
        shape(change_table(), &layout, &mut cells, "device:marc");
        assert_eq!(cells[layout.position("actor_identity").unwrap()], Cell::Text("device:marc".into()));
    }

    #[test]
    fn what_cannot_be_projected_safely_never_leaves_raw() {
        let hidden = |text: &str| !text.contains("PRIVATEMARK");
        // an unexpected object shape, a broken list, a list whose items have another shape, a scalar
        for unreadable in [
            "{\"layout\":{\"hidden\":[\"PRIVATEMARK\"]}}",
            "[{\"part\":\"view\",\"setting\":\"layout\",\"new\":{\"hidden\":[\"PRIVATEMARK\"]}",
            "[{\"unexpected\":\"PRIVATEMARK\"}]",
            "\"PRIVATEMARK\"",
            "PRIVATEMARK",
        ] {
            let out = projected(Some("\"oidc:anna\""), unreadable);
            assert!(hidden(&out), "{unreadable} left raw: {out}");
            assert_eq!(out, UNREADABLE_ITEMS);
            let layout = change_layout();
            let mut cells = change_cells(&layout, "\"anna\"", Some("json"), Some("\"oidc:anna\""), Some(unreadable));
            shape(change_table(), &layout, &mut cells, "device:marc");
            let mut json = Vec::new();
            write_json_row(&mut json, &layout.fields, &cells);
            let mut csv = Vec::new();
            write_csv_row(&mut csv, &layout.fields, &cells);
            assert!(hidden(&String::from_utf8(json).unwrap()) && hidden(&String::from_utf8(csv).unwrap()), "{unreadable} reached the output");
        }
        // an unknown owner, a missing owner and an owner that cannot be read are no owner
        for owner in [None, Some("not json at all"), Some("\"\""), Some("\"oidc:anna\"")] {
            assert!(!projected(owner, LAYOUT_ITEMS).contains("grid"), "{owner:?}");
            assert_eq!(projected(owner, "{\"x\":\"PRIVATEMARK\"}"), UNREADABLE_ITEMS, "{owner:?}");
        }
        // the event keeps its time and actor
        let layout = change_layout();
        let mut cells = change_cells(&layout, "\"anna\"", Some("json"), None, Some("{\"x\":1}"));
        shape(change_table(), &layout, &mut cells, "device:marc");
        assert_eq!(cells[layout.position("username").unwrap()], Cell::Text("anna".into()));
        assert_eq!(cells[layout.position("changed_at").unwrap()], Cell::Int(1));
    }

    #[tokio::test]
    async fn the_output_buffer_holds_its_budget_and_one_record_and_loses_nothing() {
        use sha2::Digest;
        let record = 400 * 1024;
        PEAK_PENDING.store(0, Ordering::SeqCst);
        let (sender, mut receiver) = mpsc::channel::<io::Result<Bytes>>(CHANNEL_CHUNKS);
        let reader = tokio::spawn(async move {
            let (mut total, mut digest) = (0usize, sha2::Sha256::new());
            while let Some(Ok(chunk)) = receiver.recv().await {
                total += chunk.len();
                digest.update(&chunk);
            }
            (total, digest.finalize().to_vec())
        });
        let mut sink = Sink::new(false, sender);
        let mut expected = sha2::Sha256::new();
        for n in 0..12u8 {
            let data = vec![n; record];
            expected.update(&data);
            sink.write(&data).await.unwrap();
        }
        sink.finish().await.unwrap();
        drop(sink);
        let (total, digest) = reader.await.unwrap();
        assert_eq!(total, 12 * record, "every byte arrives");
        assert_eq!(digest, expected.finalize().to_vec(), "unchanged");
        let peak = PEAK_PENDING.load(Ordering::SeqCst);
        assert!(peak <= FLUSH_BYTES + record, "the buffer held {peak} bytes, more than its budget {FLUSH_BYTES} and one record {record}");
        assert!(peak > FLUSH_BYTES / 2, "the measurement measures");
    }

    #[tokio::test]
    async fn a_download_that_is_closed_ends_the_writing_instead_of_filling_the_buffer() {
        let (sender, receiver) = mpsc::channel(1);
        let mut sink = Sink::new(false, sender);
        drop(receiver);
        let mut outcome = Ok(());
        for _ in 0..8 {
            outcome = sink.write(&vec![b'x'; FLUSH_BYTES]).await;
            if outcome.is_err() {
                break;
            }
        }
        assert!(outcome.unwrap_err().cancelled, "a closed download is a cancellation, not a failure of the service");
    }

    #[test]
    fn the_header_names_the_areas_the_tables_and_the_explanations() {
        let all = Selection { current: true, series: true, log: true, config: true, csv: false };
        let explained = explanations(all);
        for key in ["time", "unit_null", "value_null", "sparse_readings", "energy_quarter", "single_file", "log", "current"] {
            assert!(explained[key].as_str().is_some_and(|t| !t.is_empty()), "{key}");
        }
        assert!(explained["energy_quarter"].as_str().unwrap().contains("pump_total includes the assigned heat-pump amounts in the same bucket"));
        let unit_note = explained["unit_null"].as_str().unwrap();
        assert!(unit_note.contains("unit null means no unit is specified"));
        assert!(unit_note.contains("Reading availability is recorded separately."));
        assert!(Area::Current.note().contains("sequential reads of every readable catalogue point"));
        assert!(!Area::Current.note().contains("stored sample"));
        assert!(!explained["sparse_readings"].as_str().unwrap().contains("always"));
        let config = explanations(Selection { config: true, ..Selection::default() });
        assert_eq!(config.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), vec!["single_file", "time"], "an area explains nothing of another");
    }
}
