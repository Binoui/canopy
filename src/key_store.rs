use secret_service::{blocking::SecretService, EncryptionType};
use std::collections::HashMap;
use zeroize::Zeroizing;

pub(crate) fn read(attributes: &[(&str, &str)]) -> Result<Option<Zeroizing<Vec<u8>>>, ()> {
    let service = SecretService::connect(EncryptionType::Dh).map_err(|_| ())?;
    let found = service
        .search_items(attributes.iter().copied().collect())
        .map_err(|_| ())?;
    if let Some(item) = found.unlocked.into_iter().chain(found.locked).next() {
        item.unlock().map_err(|_| ())?;
        return item
            .get_secret()
            .map(Zeroizing::new)
            .map(Some)
            .map_err(|_| ());
    }
    Ok(None)
}

pub(crate) fn write(attributes: &[(&str, &str)], key: &[u8]) -> Result<(), ()> {
    write_labeled("Canopy Safe Storage", attributes, key)
}

#[cfg_attr(not(feature = "sync"), allow(dead_code))]
pub(crate) fn write_labeled(
    label: &str,
    attributes: &[(&str, &str)],
    secret: &[u8],
) -> Result<(), ()> {
    let service = SecretService::connect(EncryptionType::Dh).map_err(|_| ())?;
    let collection = service.get_default_collection().map_err(|_| ())?;
    collection.unlock().map_err(|_| ())?;
    let attributes: HashMap<_, _> = attributes.iter().copied().collect();
    collection
        .create_item(label, attributes, secret, true, "application/octet-stream")
        .map(|_| ())
        .map_err(|_| ())
}

#[cfg_attr(not(feature = "sync"), allow(dead_code))]
pub(crate) fn delete(attributes: &[(&str, &str)]) -> Result<(), ()> {
    let service = SecretService::connect(EncryptionType::Dh).map_err(|_| ())?;
    let found = service
        .search_items(attributes.iter().copied().collect())
        .map_err(|_| ())?;
    for item in found.unlocked.into_iter().chain(found.locked) {
        let _ = item.unlock();
        item.delete().map_err(|_| ())?;
    }
    Ok(())
}
