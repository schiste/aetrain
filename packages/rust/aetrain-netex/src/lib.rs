//! Streaming NeTEx -> GTFS converter for the Aetrain pipeline.
//!
//! The converter reads a NeTEx delivery (EPIP, Nordic or Italian profile; a single
//! XML file, a ZIP of XML files, nested ZIPs or a directory) in two streaming
//! passes and writes a standard GTFS archive (`agency.txt`, `stops.txt`,
//! `routes.txt`, `trips.txt`, `stop_times.txt`, `calendar_dates.txt`) that the
//! existing GTFS ingestion consumes unchanged.
//!
//! * Pass 1 collects reference data (sites, stop points, lines, routes, patterns,
//!   operators, day types) across *all* files, so references that cross file and
//!   frame boundaries resolve regardless of file order.
//! * Pass 2 streams `ServiceJourney` elements, filters by transport mode and writes
//!   trips / stop times immediately.

mod calendar;
mod catalog;
mod convert;
mod gazetteer;
mod input;
mod scope;
mod xml;

pub use convert::{
    ConversionReport, ConvertOptions, IdScope, convert_to_gtfs_zip, gtfs_route_type,
};
pub use input::ExtractionLimits;
pub use xml::NodeLimits;

pub use convert::parse_cli_date;
