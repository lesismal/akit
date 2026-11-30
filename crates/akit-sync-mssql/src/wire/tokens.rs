//! The server's tokens (fit's `tokens.go`), read one at a time out of a message's payload.

use std::fmt;

use super::packet::{MAX_PACKET_SIZE, MIN_PACKET_SIZE};
use super::types::Column;
use super::value::{Value, read_type_info, read_value};
use super::{Collation, Error, Reader, malformed, ucs2_string};

/// COLMETADATA.
pub const TOK_COLMETADATA: u8 = 0x81;
/// ROW.
pub const TOK_ROW: u8 = 0xd1;
/// NBCROW, a row with a bitmap of its NULLs.
pub const TOK_NBCROW: u8 = 0xd2;
/// DONE.
pub const TOK_DONE: u8 = 0xfd;
/// DONEPROC.
pub const TOK_DONEPROC: u8 = 0xfe;
/// DONEINPROC.
pub const TOK_DONEINPROC: u8 = 0xff;
/// RETURNSTATUS.
pub const TOK_RETURNSTATUS: u8 = 0x79;
/// RETURNVALUE.
pub const TOK_RETURNVALUE: u8 = 0xac;
/// ERROR.
pub const TOK_ERROR: u8 = 0xaa;
/// INFO.
pub const TOK_INFO: u8 = 0xab;
/// ENVCHANGE.
pub const TOK_ENVCHANGE: u8 = 0xe3;
/// LOGINACK.
pub const TOK_LOGINACK: u8 = 0xad;
/// ORDER.
pub const TOK_ORDER: u8 = 0xa9;
/// FEATUREEXTACK.
pub const TOK_FEATUREEXTACK: u8 = 0xae;
/// TABNAME.
pub const TOK_TABNAME: u8 = 0xa4;
/// COLINFO.
pub const TOK_COLINFO: u8 = 0xa5;
/// SESSIONSTATE.
pub const TOK_SESSIONSTATE: u8 = 0xe4;
/// SSPI.
pub const TOK_SSPI: u8 = 0xed;

/// DONE's status: more results follow.
pub const DONE_MORE: u16 = 0x01;
/// DONE's status: the statement failed.
pub const DONE_ERROR: u16 = 0x02;
/// DONE's status: its row count is valid.
pub const DONE_COUNT: u16 = 0x10;
/// DONE's status: it acknowledges an attention.
pub const DONE_ATTN: u16 = 0x20;
/// DONE's status: a severe error ended the session.
pub const DONE_SRVERROR: u16 = 0x100;

/// The ENVCHANGE types the client follows.
const ENV_DATABASE: u8 = 1;
const ENV_PACKET_SIZE: u8 = 4;
const ENV_COLLATION: u8 = 7;
const ENV_BEGIN_TX: u8 = 8;
const ENV_COMMIT_TX: u8 = 9;
const ENV_ROLLBACK_TX: u8 = 10;
const ENV_TX_ENDED: u8 = 17;
const ENV_ROUTING: u8 = 20;

/// Which of the three DONE tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoneKind {
    /// DONE, a statement's (a batch's).
    Done,
    /// DONEPROC, a stored procedure's.
    Proc,
    /// DONEINPROC, a statement's within a procedure.
    InProc,
}

/// A DONE, DONEPROC or DONEINPROC token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Done {
    /// Which token.
    pub kind: DoneKind,
    /// The status bits, the `DONE_` constants.
    pub status: u16,
    /// The current command.
    pub cur_cmd: u16,
    /// The rows the statement touched, when [`DONE_COUNT`] is set.
    pub row_count: u64,
}

impl Done {
    /// Whether it ends the answer: a DONE or DONEPROC without [`DONE_MORE`].
    #[must_use]
    pub fn is_final(&self) -> bool {
        self.kind != DoneKind::InProc && self.status & DONE_MORE == 0
    }

    /// The rows it adds to the answer's affected count: its count when valid, but a DONEPROC's,
    /// which repeats its statements'.
    #[must_use]
    pub fn affected(&self) -> u64 {
        if self.status & DONE_COUNT != 0 && self.kind != DoneKind::Proc {
            self.row_count
        } else {
            0
        }
    }

    /// Whether it acknowledges an attention.
    #[must_use]
    pub fn attention(&self) -> bool {
        self.status & DONE_ATTN != 0
    }

    /// Whether the server reports a severe error that ended the session.
    #[must_use]
    pub fn server_error(&self) -> bool {
        self.status & DONE_SRVERROR != 0
    }
}

/// An ERROR or INFO token of the server.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerError {
    /// The message's number.
    pub number: i32,
    /// Its state.
    pub state: u8,
    /// Its class (severity); 20 and above end the session.
    pub class: u8,
    /// The text.
    pub message: String,
    /// The server's name.
    pub server: String,
    /// The procedure it came from, if any.
    pub proc_name: String,
    /// The line of the batch or procedure.
    pub line: i32,
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "mssql: error {}, class {}, state {}: {}",
            self.number, self.class, self.state, self.message
        )?;
        if !self.proc_name.is_empty() {
            write!(f, " (in {}, line {})", self.proc_name, self.line)?;
        }
        Ok(())
    }
}

impl std::error::Error for ServerError {}

/// An ENVCHANGE, as the client follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvChange {
    /// The session's database.
    Database(String),
    /// The packet size the server set; `None` when its text is not a size from 512 to 32767,
    /// which the client ignores.
    PacketSize(Option<usize>),
    /// The database's default collation; `None` when it is not 5 bytes.
    Collation(Option<Collation>),
    /// A transaction began: its descriptor, `None` when it is not 8 bytes.
    BeginTransaction(Option<[u8; 8]>),
    /// The transaction was committed: the descriptor is zeros again.
    CommitTransaction,
    /// The transaction was rolled back.
    RollbackTransaction,
    /// The transaction ended (a distributed one's).
    TransactionEnded,
    /// Azure's routing: the server to go on to.
    Routing {
        /// Its host.
        host: String,
        /// Its port.
        port: u16,
    },
    /// Another type, which the client does not follow.
    Other(u8),
}

impl EnvChange {
    /// Whether it ends the transaction, its descriptor back to zeros.
    #[must_use]
    pub fn ends_transaction(&self) -> bool {
        matches!(
            self,
            EnvChange::CommitTransaction
                | EnvChange::RollbackTransaction
                | EnvChange::TransactionEnded
        )
    }
}

/// A LOGINACK.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoginAck {
    /// The interface (1, SQL).
    pub interface: u8,
    /// The TDS version the server speaks.
    pub tds_version: u32,
    /// The server program's name.
    pub prog_name: String,
    /// Its version: major, minor, and the build's two bytes.
    pub prog_version: [u8; 4],
}

/// A token of the server's answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// A result set's columns; `None` for a COLMETADATA of no columns (0xffff).
    ColMetadata(Option<Vec<Column>>),
    /// A row, ROW or NBCROW, a value for each of the current result set's columns.
    Row(Vec<Value>),
    /// DONE, DONEPROC or DONEINPROC.
    Done(Done),
    /// A procedure's return status.
    ReturnStatus(i32),
    /// An output parameter's value.
    ReturnValue {
        /// The parameter's name, with its `@`.
        name: String,
        /// Its type.
        column: Column,
        /// Its value.
        value: Value,
    },
    /// An error.
    Error(ServerError),
    /// An informational message: PRINT, RAISERROR below class 11, "changed database context".
    Info(ServerError),
    /// A change of the session's environment.
    EnvChange(EnvChange),
    /// The login's acknowledgement.
    LoginAck(LoginAck),
    /// The ORDER BY's column numbers.
    Order(Vec<u16>),
    /// The features the server acknowledged, each its id and data.
    FeatureExtAck(Vec<(u8, Vec<u8>)>),
    /// SSPI's next token from the server.
    Sspi(Vec<u8>),
    /// A token the client passes over: TABNAME, COLINFO, SESSIONSTATE.
    Skipped(u8),
}

/// Reads the server's tokens out of a message's payload, keeping the current result set's
/// columns, which its rows need.
#[derive(Debug, Clone)]
pub struct Decoder {
    cols: Vec<Column>,
    max_value_bytes: usize,
}

impl Decoder {
    /// A decoder that refuses a value (a PLP stream, a text, a `sql_variant`) of more than
    /// `max_value_bytes` bytes.
    #[must_use]
    pub fn new(max_value_bytes: usize) -> Decoder {
        Decoder {
            cols: Vec::new(),
            max_value_bytes,
        }
    }

    /// The current result set's columns.
    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.cols
    }

    /// The token `buf` begins with, and how many bytes it took.
    ///
    /// # Errors
    ///
    /// [`Error::NeedMore`] when `buf` ends inside the token: nothing was taken, and the call is
    /// made again with more bytes. [`Error::Malformed`] for bytes that are not a token the
    /// client reads (the connection cannot go on), [`Error::TooLarge`] for a value past the
    /// bound.
    pub fn next(&mut self, buf: &[u8]) -> Result<(Token, usize), Error> {
        let mut r = Reader::new(buf);
        let tok = r.u8()?;
        let t = match tok {
            TOK_COLMETADATA => {
                let cols = colmetadata(&mut r)?;
                self.cols = cols.clone().unwrap_or_default();
                Token::ColMetadata(cols)
            }
            TOK_ROW | TOK_NBCROW => Token::Row(self.row(&mut r, tok == TOK_NBCROW)?),
            TOK_DONE | TOK_DONEPROC | TOK_DONEINPROC => {
                let kind = match tok {
                    TOK_DONE => DoneKind::Done,
                    TOK_DONEPROC => DoneKind::Proc,
                    _ => DoneKind::InProc,
                };
                let status = r.u16()?;
                let cur_cmd = r.u16()?;
                let row_count = r.u64()?;
                Token::Done(Done {
                    kind,
                    status,
                    cur_cmd,
                    row_count,
                })
            }
            TOK_RETURNSTATUS => Token::ReturnStatus(i32::from_le_bytes(r.array()?)),
            TOK_RETURNVALUE => self.return_value(&mut r)?,
            TOK_ERROR => Token::Error(message(&mut r)?),
            TOK_INFO => Token::Info(message(&mut r)?),
            TOK_ENVCHANGE => Token::EnvChange(env_change(&mut r)?),
            TOK_LOGINACK => Token::LoginAck(login_ack(&mut r)?),
            TOK_ORDER => {
                let n = usize::from(r.u16()?);
                let b = r.take(n)?;
                Token::Order(
                    b.chunks_exact(2)
                        .map(|c| {
                            u16::from_le_bytes([
                                c.first().copied().unwrap_or(0),
                                c.get(1).copied().unwrap_or(0),
                            ])
                        })
                        .collect(),
                )
            }
            TOK_TABNAME | TOK_COLINFO => {
                let n = usize::from(r.u16()?);
                r.skip(n)?;
                Token::Skipped(tok)
            }
            TOK_SESSIONSTATE => {
                let n = usize::try_from(r.u32()?).unwrap_or(usize::MAX);
                r.skip(n)?;
                Token::Skipped(tok)
            }
            TOK_SSPI => {
                let n = usize::from(r.u16()?);
                Token::Sspi(r.take(n)?.to_vec())
            }
            TOK_FEATUREEXTACK => {
                let mut feats = Vec::new();
                loop {
                    let id = r.u8()?;
                    if id == 0xff {
                        break;
                    }
                    let n = usize::try_from(r.u32()?).unwrap_or(usize::MAX);
                    feats.push((id, r.take(n)?.to_vec()));
                }
                Token::FeatureExtAck(feats)
            }
            _ => {
                return Err(malformed(format!(
                    "the server sent a token 0x{tok:02x} the client does not know"
                )));
            }
        };
        Ok((t, r.pos()))
    }

    fn row(&self, r: &mut Reader<'_>, nbc: bool) -> Result<Vec<Value>, Error> {
        let bitmap = if nbc {
            r.take(self.cols.len().div_ceil(8))?
        } else {
            &[]
        };
        let mut vals = Vec::with_capacity(self.cols.len());
        for (i, c) in self.cols.iter().enumerate() {
            let null = nbc && bitmap.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0);
            vals.push(if null {
                Value::Null
            } else {
                read_value(r, c, self.max_value_bytes)?
            });
        }
        Ok(vals)
    }

    fn return_value(&self, r: &mut Reader<'_>) -> Result<Token, Error> {
        r.u16()?; // ordinal
        let name = r.b_varchar()?;
        let [_status, u0, u1, u2, u3, f0, f1] = r.array()?;
        let mut column = read_type_info(r, false)?;
        column.name.clone_from(&name);
        column.user_type = u32::from_le_bytes([u0, u1, u2, u3]);
        column.flags = u16::from_le_bytes([f0, f1]);
        let value = read_value(r, &column, self.max_value_bytes)?;
        Ok(Token::ReturnValue {
            name,
            column,
            value,
        })
    }
}

fn colmetadata(r: &mut Reader<'_>) -> Result<Option<Vec<Column>>, Error> {
    let n = r.u16()?;
    if n == 0xffff {
        return Ok(None);
    }
    // Not reserved by the count, which the server sends: each column takes bytes.
    let mut cols = Vec::new();
    for _ in 0..n {
        let [u0, u1, u2, u3, f0, f1] = r.array()?;
        let mut c = read_type_info(r, true)?;
        c.user_type = u32::from_le_bytes([u0, u1, u2, u3]);
        c.flags = u16::from_le_bytes([f0, f1]);
        c.name = r.b_varchar()?;
        cols.push(c);
    }
    Ok(Some(cols))
}

fn message(r: &mut Reader<'_>) -> Result<ServerError, Error> {
    let n = usize::from(r.u16()?);
    let b = r.take(n)?;
    let bad = || malformed("a malformed error message");
    if b.len() < 8 {
        return Err(bad());
    }
    let mut m = Reader::new(b);
    let short = |_| bad();
    let number = i32::from_le_bytes(m.array().map_err(short)?);
    let state = m.u8().map_err(short)?;
    let class = m.u8().map_err(short)?;
    let message = m.us_varchar().map_err(short)?;
    let server = m.b_varchar().map_err(short)?;
    let proc_name = m.b_varchar().map_err(short)?;
    let line = i32::from_le_bytes(m.array().map_err(short)?);
    Ok(ServerError {
        number,
        state,
        class,
        message,
        server,
        proc_name,
        line,
    })
}

fn env_change(r: &mut Reader<'_>) -> Result<EnvChange, Error> {
    let n = usize::from(r.u16()?);
    let b = r.take(n)?;
    let bad = || malformed("a malformed ENVCHANGE");
    let (&typ, b) = match b {
        [typ, rest @ ..] if !rest.is_empty() => (typ, rest),
        _ => return Err(bad()),
    };
    // The new value: a B_VARCHAR or a B_VARBYTE, by type.
    let k = usize::from(b.first().copied().unwrap_or(0));
    let e = match typ {
        ENV_DATABASE | ENV_PACKET_SIZE => {
            let v = ucs2_string(
                b.get(1..)
                    .and_then(|x| x.get(..k.saturating_mul(2)))
                    .ok_or_else(bad)?,
            );
            if typ == ENV_DATABASE {
                EnvChange::Database(v)
            } else {
                EnvChange::PacketSize(
                    v.parse::<usize>()
                        .ok()
                        .filter(|s| (MIN_PACKET_SIZE..=MAX_PACKET_SIZE).contains(s)),
                )
            }
        }
        ENV_COLLATION | ENV_BEGIN_TX => {
            let v = b.get(1..).and_then(|x| x.get(..k)).ok_or_else(bad)?;
            if typ == ENV_COLLATION {
                EnvChange::Collation(<[u8; 5]>::try_from(v).ok().map(Collation))
            } else {
                EnvChange::BeginTransaction(<[u8; 8]>::try_from(v).ok())
            }
        }
        ENV_COMMIT_TX => EnvChange::CommitTransaction,
        ENV_ROLLBACK_TX => EnvChange::RollbackTransaction,
        ENV_TX_ENDED => EnvChange::TransactionEnded,
        ENV_ROUTING => {
            // RoutingDataValueLength, then the protocol (0, TCP), the port and the server, a
            // US_VARCHAR.
            let bad = || malformed("a malformed routing ENVCHANGE");
            let mut m = Reader::new(b);
            let [_, _, protocol, p0, p1, k0, k1] = m.array().map_err(|_| bad())?;
            if protocol != 0 {
                return Err(bad());
            }
            let k = usize::from(u16::from_le_bytes([k0, k1]));
            if k == 0 {
                return Err(bad());
            }
            let host = ucs2_string(m.take(k.saturating_mul(2)).map_err(|_| bad())?);
            EnvChange::Routing {
                host,
                port: u16::from_le_bytes([p0, p1]),
            }
        }
        other => EnvChange::Other(other),
    };
    Ok(e)
}

fn login_ack(r: &mut Reader<'_>) -> Result<LoginAck, Error> {
    let n = usize::from(r.u16()?);
    let b = r.take(n)?;
    let bad = |_| malformed("a malformed LOGINACK");
    let mut m = Reader::new(b);
    Ok(LoginAck {
        interface: m.u8().map_err(bad)?,
        tds_version: u32::from_be_bytes(m.array().map_err(bad)?),
        prog_name: m.b_varchar().map_err(bad)?,
        prog_version: m.array().map_err(bad)?,
    })
}
