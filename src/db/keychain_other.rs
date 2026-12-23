use futures::executor::block_on;
use oo7::Keyring;

/// What an entry is found by.
fn names<'a>(service: &'a str, id: &'a str) -> [(&'a str, &'a str); 2] {
    [("service", service), ("account", id)]
}

/// The store, unlocked (the desktop asks for its password if it's locked).
async fn store() -> oo7::Result<Keyring> {
    let store = Keyring::new().await?;
    store.unlock().await?;
    Ok(store)
}

pub fn read(service: &str, id: &str) -> Option<String> {
    block_on(async {
        let found = store().await?.search_items(&names(service, id)).await?;
        let Some(item) = found.first() else { return Ok(None) };
        let secret = item.secret().await?;
        Ok::<_, oo7::Error>(String::from_utf8(secret.to_vec()).ok())
    })
    .ok()
    .flatten()
}

pub fn write(service: &str, id: &str, secret: &str) -> Result<(), String> {
    block_on(async { store().await?.create_item(service, &names(service, id), secret, true).await })
        .map_err(|e| format!("Couldn't save in the password store (a desktop's keyring, such as GNOME Keyring or KWallet, has to be running): {e}"))
}

pub fn delete(service: &str, id: &str) {
    block_on(async { store().await?.delete(&names(service, id)).await }).ok();
}

#[cfg(test)]
mod tests {
    /// The real store (OSKL_DB_LIVE=1): written, replaced, read back, deleted.
    #[test]
    fn the_store_round_trip() {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (svc, id) = ("OSKL Code test", "round-trip");
        super::write(svc, id, "first").unwrap();
        super::write(svc, id, "p@ss \"q\" ✓").unwrap();
        assert_eq!(super::read(svc, id).as_deref(), Some("p@ss \"q\" ✓"));
        super::delete(svc, id);
        assert_eq!(super::read(svc, id), None);
    }
}
