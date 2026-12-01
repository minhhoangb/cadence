use rusqlite::{Connection, OpenFlags};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = std::env::var("RELAY_DATABASE")?;
    let destination = std::env::var("RELAY_BACKUP_DESTINATION")?;
    if source == destination {
        return Err("Backup destination must differ from the database".into());
    }
    let c = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.backup("main", &destination, None::<fn(rusqlite::backup::Progress)>)?;
    let backup = Connection::open_with_flags(destination, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let integrity: String = backup.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err("Backup integrity check failed".into());
    }
    println!("Consistent relay backup verified. Encrypt before off-host storage.");
    Ok(())
}
