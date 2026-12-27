//! Independently checksummed zlib blocks, written in the same transaction as their source.
use crate::sql::{Connection, Value};
use crate::{Error, Result, store::digest};
const THRESHOLD: usize = 16 * 1024;
const MAX: usize = 16 * 1024 * 1024;
// NUL cannot appear in a source accepted by either ingestion path.
const POINTER: &[u8] = b"\0HXZ1";

pub(crate) async fn encode<'a>(
    db: &Connection,
    key: (&str, &str, i64),
    bytes: &'a [u8],
) -> Result<&'a [u8]> {
    if bytes.len() <= THRESHOLD {
        return Ok(bytes);
    }
    if bytes.len() > MAX {
        return Err(Error::Invalid("source too large"));
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(bytes, 3);
    let checksum = digest(&compressed);
    db.execute("INSERT INTO archive_blocks(scope,id,revision,compressed,original_bytes,checksum) VALUES(?,?,?,?,?,?)",
        (key.0,key.1,key.2,compressed,bytes.len() as i64,checksum)).await?;
    Ok(POINTER)
}

pub(crate) async fn decode(
    db: &Connection,
    key: (&str, &str, i64),
    body: Vec<u8>,
) -> Result<Vec<u8>> {
    if body != POINTER {
        return Ok(body);
    }
    let row=db.query("SELECT compressed,original_bytes,checksum FROM archive_blocks WHERE scope=? AND id=? AND revision=?",key).await?.next().await?.ok_or(Error::Integrity)?;
    let Value::Blob(compressed) = row.get_value(0)? else {
        return Err(Error::Integrity);
    };
    let length = usize::try_from(row.get::<i64>(1)?).map_err(|_| Error::Integrity)?;
    if !(THRESHOLD + 1..=MAX).contains(&length) || digest(&compressed) != row.get::<String>(2)? {
        return Err(Error::Integrity);
    }
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&compressed, length)
        .map_err(|_| Error::Integrity)?;
    if bytes.len() != length {
        return Err(Error::Integrity);
    }
    Ok(bytes)
}
