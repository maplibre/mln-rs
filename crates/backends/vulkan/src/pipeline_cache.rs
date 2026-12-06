// What a GPU's pipeline cache held when a `VulkanGpu` on it last saved it,
// which seeds the pipeline cache of the next one: the renderer of each map
// makes the same pipelines. It is kept in memory for the process, and in the
// disk cache (`mln_gfx::disk_cache`) for the next process, which then makes
// its pipelines without compiling their shaders again.
//
// The data is kept for a GPU and driver: its vendor and device IDs, driver
// version and pipeline cache UUID, which the data's own header names too. The
// driver checks that header again when it reads the data, and ignores data of
// another GPU or driver.

use ash::vk;
use mln_gfx::disk_cache::{self, DiskCache};
use mln_gfx::util_hash::HashMap;
use parking_lot::Mutex;

use crate::log_target;

/// A GPU and driver whose pipeline cache data is kept: its vendor ID,
/// device ID, driver version and pipeline cache UUID.
type Key = [u8; 12 + vk::UUID_SIZE];

/// The data of each GPU's pipeline cache, as last saved or loaded.
static PIPELINE_CACHES: Mutex<Option<HashMap<Key, Vec<u8>>>> = Mutex::new(None);

fn key(properties: &vk::PhysicalDeviceProperties) -> Key {
    let mut key = [0; 12 + vk::UUID_SIZE];
    key[..4].copy_from_slice(&properties.vendor_id.to_le_bytes());
    key[4..8].copy_from_slice(&properties.device_id.to_le_bytes());
    key[8..12].copy_from_slice(&properties.driver_version.to_le_bytes());
    key[12..].copy_from_slice(&properties.pipeline_cache_uuid);
    key
}

/// The disk cache's entry of `key`.
fn entry_name(key: &Key) -> String {
    disk_cache::entry_name("pipelines", key)
}

/// The data a new pipeline cache on the GPU of `properties` starts from:
/// what was last saved in this process, or else in the disk cache. Empty
/// without either.
pub(crate) fn seed(properties: &vk::PhysicalDeviceProperties) -> Vec<u8> {
    seed_from(properties, DiskCache::open("vulkan").as_ref())
}

/// Saves `data` of a pipeline cache on the GPU of `properties` for the next
/// pipeline cache on it, and writes it to the disk cache if it changed.
pub(crate) fn save(properties: &vk::PhysicalDeviceProperties, data: Vec<u8>) {
    save_to(properties, data, DiskCache::open("vulkan").as_ref());
}

fn seed_from(properties: &vk::PhysicalDeviceProperties, disk: Option<&DiskCache>) -> Vec<u8> {
    let key = key(properties);
    let mut caches = PIPELINE_CACHES.lock();
    let caches = caches.get_or_insert_default();
    if let Some(data) = caches.get(&key) {
        return data.clone();
    }
    let Some(data) = disk.and_then(|disk| disk.load(&entry_name(&key), &key)) else { return Vec::new() };
    tracing::debug!(target: log_target::RENDER, len = data.len(), "pipeline cache loaded from disk");
    caches.insert(key, data.clone());
    data
}

fn save_to(properties: &vk::PhysicalDeviceProperties, data: Vec<u8>, disk: Option<&DiskCache>) {
    let key = key(properties);
    let mut caches = PIPELINE_CACHES.lock();
    let caches = caches.get_or_insert_default();
    // The data grows with each pipeline added. Some drivers, such as
    // MoltenVK, write the same pipelines in another order each time, so data
    // of the length saved is taken to hold the same pipelines.
    if caches.get(&key).is_some_and(|saved| saved.len() == data.len()) {
        return;
    }
    // Written holding the lock, so that the file ends with the data saved
    // last.
    if let Some(disk) = disk {
        disk.store(&entry_name(&key), &key, &data);
    }
    caches.insert(key, data);
}

/// The disk cache's data for the GPU of `properties`.
#[cfg(test)]
pub(crate) fn stored(properties: &vk::PhysicalDeviceProperties) -> Option<Vec<u8>> {
    let key = key(properties);
    DiskCache::open("vulkan")?.load(&entry_name(&key), &key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn properties(uuid: u8) -> vk::PhysicalDeviceProperties {
        vk::PhysicalDeviceProperties {
            vendor_id: 0x1234,
            device_id: 0x5678,
            driver_version: 42,
            pipeline_cache_uuid: [uuid; vk::UUID_SIZE],
            ..vk::PhysicalDeviceProperties::default()
        }
    }

    // Each test uses UUIDs of its own: the in-memory caches are the
    // process's.

    #[test]
    fn saved_data_seeds_the_next_process() {
        let dir = tempfile::tempdir().unwrap();
        let disk = DiskCache::at(dir.path().to_owned());
        let gpu = properties(1);
        assert_eq!(seed_from(&gpu, Some(&disk)), Vec::<u8>::new());
        save_to(&gpu, b"pipelines".to_vec(), Some(&disk));
        assert_eq!(seed_from(&gpu, Some(&disk)), b"pipelines");

        // A new process: nothing in memory.
        PIPELINE_CACHES.lock().get_or_insert_default().remove(&key(&gpu));
        assert_eq!(seed_from(&gpu, Some(&disk)), b"pipelines");
    }

    #[test]
    fn data_of_another_gpu_or_driver_is_not_a_seed() {
        let dir = tempfile::tempdir().unwrap();
        let disk = DiskCache::at(dir.path().to_owned());
        let gpu = properties(2);
        save_to(&gpu, b"pipelines".to_vec(), Some(&disk));
        let other_uuid = properties(3);
        let other_driver = vk::PhysicalDeviceProperties { driver_version: 43, ..gpu };
        let other_device = vk::PhysicalDeviceProperties { device_id: 0x5679, ..gpu };
        for other in [other_uuid, other_driver, other_device] {
            assert_eq!(seed_from(&other, Some(&disk)), Vec::<u8>::new());
        }
    }

    #[test]
    fn an_entry_of_another_key_under_the_same_name_is_not_a_seed() {
        let dir = tempfile::tempdir().unwrap();
        let disk = DiskCache::at(dir.path().to_owned());
        let gpu = properties(4);
        disk.store(&entry_name(&key(&gpu)), b"another key", b"pipelines");
        assert_eq!(seed_from(&gpu, Some(&disk)), Vec::<u8>::new());
    }

    #[test]
    fn data_of_the_saved_length_is_not_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let disk = DiskCache::at(dir.path().to_owned());
        let gpu = properties(5);
        save_to(&gpu, b"pipelines".to_vec(), Some(&disk));
        let path = dir.path().join(entry_name(&key(&gpu)));
        std::fs::remove_file(&path).unwrap();
        save_to(&gpu, b"pipelines".to_vec(), Some(&disk));
        save_to(&gpu, b"linespipe".to_vec(), Some(&disk));
        assert!(!path.exists());
        save_to(&gpu, b"more pipelines".to_vec(), Some(&disk));
        assert!(path.exists());
    }

    #[test]
    fn without_a_disk_cache_data_stays_in_memory() {
        let gpu = properties(6);
        save_to(&gpu, b"pipelines".to_vec(), None);
        assert_eq!(seed_from(&gpu, None), b"pipelines");
    }
}
