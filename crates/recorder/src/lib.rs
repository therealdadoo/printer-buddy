//! Connections to printers: the Centauri Carbon 2, Klipper through Moonraker, any printer behind OctoPrint,
//! Prusa's printers through PrusaLink, and those of Bambu Lab.
pub mod bambu;
pub mod bgcode;
pub mod discovery;
pub mod gcode;
pub mod http;
pub mod layers;
pub mod moonraker;
pub mod octoprint;
pub mod prusalink;
pub mod protocol;
pub mod record;
pub mod report;
pub mod rest;
pub mod session;
pub mod tls;
pub mod tracker;
