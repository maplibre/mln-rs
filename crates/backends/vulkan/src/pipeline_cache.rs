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

mod saver;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use ash::vk;
use mln_gfx::disk_cache::{self, DiskCache};
use mln_gfx::util_hash::HashMap;
use parking_lot::Mutex;

use self::saver::Saver;
use crate::{device, log_target};

/// How long after a renderer's last new pipeline its pipeline cache is
/// saved, so that a process that ends without dropping the renderer, as a
/// mobile app's often does, keeps its pipelines.
const SAVE_DELAY: Duration = Duration::from_secs(1);

/// A GPU and driver whose pipeline cache data is kept: its vendor ID,
/// device ID, driver version and pipeline cache UUID.
type Key = [u8; 12 + vk::UUID_SIZE];

/// A GPU's pipeline cache data.
struct Saved {
    /// The data last saved or loaded.
    data: Vec<u8>,
    /// The disk cache's directory that holds data of this length: where it
    /// was last written to or read from.
    persisted: Option<(PathBuf, usize)>,
}

/// The data of each GPU's pipeline cache.
static PIPELINE_CACHES: Mutex<Option<HashMap<Key, Saved>>> = Mutex::new(None);

/// The saver of the renderers' pipeline caches, if its thread started.
static SAVER: LazyLock<Option<Saver>> = LazyLock::new(Saver::new);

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
/// pipeline cache on it, and writes it to the disk cache unless the disk
/// cache holds data of its length already.
pub(crate) fn save(properties: &vk::PhysicalDeviceProperties, data: Vec<u8>) {
    save_to(properties, data, DiskCache::open("vulkan").as_ref());
}

/// An ID for a device's saves, which [`schedule_save`] and
/// [`drop_pending_save`] take.
pub(crate) fn next_save_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Saves `cache` of `shared` on the saver's thread once [`SAVE_DELAY`] passes
/// without another schedule of `id`. Holds only a weak reference to `shared`
/// so the device can still drop once all renderers and callers let go; while
/// reading `cache`, the job holds a strong `Arc<device::Shared>` so `cache`
/// stays alive until `get_pipeline_cache_data` returns. Returns whether the
/// save was scheduled: not where the saver's thread couldn't start.
///
/// # Safety
///
/// `cache` is owned by `shared` and destroyed only in `device::Shared::drop`.
pub(crate) unsafe fn schedule_save(id: u64, shared: &Arc<device::Shared>, cache: vk::PipelineCache) -> bool {
    let Some(saver) = &*SAVER else { return false };
    let weak = Arc::downgrade(shared);
    saver.schedule(
        id,
        SAVE_DELAY,
        Arc::new(move || {
            let Some(shared) = weak.upgrade() else { return };
            shared.clear_pipeline_cache_dirty();
            // SAFETY: `shared` is alive for the duration of this call (its
            // `Drop` destroys `cache` only once the last `Arc<Shared>` drops),
            // and Vulkan lets a thread read a pipeline cache's data while
            // another makes pipelines through it.
            match unsafe { shared.device().get_pipeline_cache_data(cache) } {
                Ok(data) => save(shared.properties(), data),
                Err(error) => {
                    tracing::debug!(target: log_target::RENDER, %error, "the pipeline cache's data is unavailable");
                }
            }
        }),
    );
    true
}

/// Drops any pending (non-running) save of `id` without blocking. Used from
/// `device::Shared::drop`, which may run on the saver's thread after the
/// running save drops the last `Arc<device::Shared>`.
pub(crate) fn drop_pending_save(id: u64) -> bool {
    SAVER.as_ref().is_some_and(|saver| saver.drop_pending(id))
}

fn seed_from(properties: &vk::PhysicalDeviceProperties, disk: Option<&DiskCache>) -> Vec<u8> {
    let key = key(properties);
    let mut caches = PIPELINE_CACHES.lock();
    let caches = caches.get_or_insert_default();
    if let Some(saved) = caches.get(&key) {
        return saved.data.clone();
    }
    let Some(disk) = disk else { return Vec::new() };
    let Some(data) = disk.load(&entry_name(&key), &key) else { return Vec::new() };
    tracing::debug!(target: log_target::RENDER, len = data.len(), "pipeline cache loaded from disk");
    let persisted = Some((disk.path().to_owned(), data.len()));
    caches.insert(key, Saved { data: data.clone(), persisted });
    data
}

fn save_to(properties: &vk::PhysicalDeviceProperties, data: Vec<u8>, disk: Option<&DiskCache>) {
    let key = key(properties);
    let mut caches = PIPELINE_CACHES.lock();
    let saved = caches.get_or_insert_default().entry(key).or_insert(Saved { data: Vec::new(), persisted: None });
    // The data grows with each pipeline added. Some drivers, such as
    // MoltenVK, write the same pipelines in another order each time, so data
    // of the length on disk is taken to hold the same pipelines. Written
    // holding the lock, so that the file ends with the data saved last.
    if let Some(disk) = disk {
        let target = (disk.path().to_owned(), data.len());
        if saved.persisted.as_ref() != Some(&target) && disk.store(&entry_name(&key), &key, &data) {
            saved.persisted = Some(target);
        }
    }
    saved.data = data;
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

    #[test]
    fn data_saved_while_the_disk_cache_was_off_is_written_once_it_is_on() {
        let dir = tempfile::tempdir().unwrap();
        let gpu = properties(7);
        disk_cache::set_directory(None);
        save(&gpu, b"pipelines".to_vec());
        disk_cache::set_directory(Some(dir.path().to_owned()));
        save(&gpu, b"pipelines".to_vec());
        assert_eq!(stored(&gpu).as_deref(), Some(&b"pipelines"[..]));
    }

    #[test]
    fn data_is_written_to_each_directory_the_disk_cache_moves_to() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let gpu = properties(8);
        for dir in [&first, &second] {
            save_to(&gpu, b"pipelines".to_vec(), Some(&DiskCache::at(dir.path().to_owned())));
        }
        for dir in [&first, &second] {
            assert!(dir.path().join(entry_name(&key(&gpu))).exists(), "{}", dir.path().display());
        }
    }

    #[test]
    fn a_failed_write_is_retried_by_the_next_save() {
        let dir = tempfile::tempdir().unwrap();
        let gpu = properties(9);
        // A disk cache whose directory is a file, which can't be made.
        let blocked = dir.path().join("blocked");
        std::fs::write(&blocked, b"").unwrap();
        save_to(&gpu, b"pipelines".to_vec(), Some(&DiskCache::at(blocked.clone())));
        std::fs::remove_file(&blocked).unwrap();
        save_to(&gpu, b"pipelines".to_vec(), Some(&DiskCache::at(blocked.clone())));
        assert!(blocked.join(entry_name(&key(&gpu))).exists());
    }
}
