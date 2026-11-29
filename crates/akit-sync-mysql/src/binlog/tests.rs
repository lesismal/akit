//! The binlog decoder's tests (fit's `sync/mysql/binlog` tests): events built by hand for each
//! decoder, the binlogs captured from MySQL 5.7, 8.0 and 8.4 and MariaDB 10.11 and 11 decoded to
//! the rows their workload wrote, and every captured event changed and cut, and random files,
//! decoded without a panic.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod decode;
mod fuzz;
mod helpers;
mod json;
mod workload;
