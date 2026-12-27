//! The drives of the PC: which ones hold file systems in use, their size and
//! their traffic.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::machine::text;
use crate::model::{Drive, DriveKind};

/// How long since the last search before the drives are looked for again.
const SEARCH_EVERY: Duration = Duration::from_secs(30);
/// How deep the search follows the slaves of a device.
const LEVELS: usize = 8;
/// The bytes in one sector, as `/proc/diskstats` counts them.
const SECTOR: u64 = 512;

/// One drive of the last search, in the order it is listed.
struct Found {
    /// "System", "Home" or "Drive 3" — never the device name.
    name: String,
    /// The device name, to match the line of diskstats. Never shown.
    device: String,
    kind: DriveKind,
    used: u64,
    total: u64,
}

/// One file system in use, from a line of `/proc/self/mountinfo`.
struct Mount {
    /// The major:minor of its block device, as written.
    numbers: String,
    /// Its mount point, with the escapes decoded.
    point: String,
    /// Its type, such as `ext4`.
    kind: String,
    /// Its source, such as `/dev/nvme1n1p3`.
    source: String,
}

/// Asks for the size of the file system at a mount point: total and used, in
/// bytes. Tests make sizes up.
type Size = dyn Fn(&Path) -> Option<(u64, u64)>;

/// Reads the drives of the PC. It keeps the drives of the last search and the
/// last counters, to tell what happened since.
pub struct DriveReader {
    /// The folder that holds `proc` and `sys`.
    root: PathBuf,
    /// Asks for the size of the file system at a mount point: total and used,
    /// in bytes. Tests make sizes up.
    size: Box<Size>,
    /// The drives of the last search, in the order they are listed.
    found: Vec<Found>,
    /// The time since the last search. `None` before the first.
    since: Option<Duration>,
    /// The names in the last diskstats, to tell a change.
    names: HashSet<String>,
    /// The sectors read and written of the last call, by device name.
    counters: HashMap<String, (u64, u64)>,
}

/// The size of the file system at a mount point: total and used, in bytes.
fn size_at(path: &Path) -> Option<(u64, u64)> {
    let stat = rustix::fs::statvfs(path).ok()?;
    let total = stat.f_blocks.checked_mul(stat.f_frsize)?;
    let used = stat
        .f_blocks
        .checked_sub(stat.f_bfree)?
        .checked_mul(stat.f_frsize)?;
    Some((total, used))
}

impl Default for DriveReader {
    fn default() -> Self {
        Self::new()
    }
}

impl DriveReader {
    pub fn new() -> Self {
        Self::at(Path::new("/"))
    }

    fn at(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            size: Box::new(size_at),
            found: Vec::new(),
            since: None,
            names: HashSet::new(),
            counters: HashMap::new(),
        }
    }

    /// The drives with file systems in use, with rates since the last call,
    /// `elapsed` ago. All rates are 0 on the first call.
    pub fn read(&mut self, elapsed: Duration) -> Vec<Drive> {
        let stats = disk_stats(self.root.join("proc/diskstats"));
        let names: HashSet<String> = stats.keys().cloned().collect();
        let changed = names != self.names;
        self.names = names;
        self.since = self.since.map(|time| time.saturating_add(elapsed));
        if self.since.is_none_or(|time| time >= SEARCH_EVERY) || changed {
            self.since = Some(Duration::ZERO);
            self.found = self.search();
        }
        let seconds = elapsed.as_secs_f64();
        let rate = |sectors: u64| {
            if elapsed.is_zero() {
                0.0
            } else {
                sectors.saturating_mul(SECTOR) as f64 / seconds
            }
        };
        let mut drives = Vec::with_capacity(self.found.len());
        let mut counters = HashMap::with_capacity(self.found.len());
        for found in &self.found {
            let now = stats.get(&found.device).copied();
            let before = self.counters.get(&found.device).copied();
            let (read, written) = match now.zip(before) {
                Some(((read, written), (old_read, old_written))) => {
                    // A counter that fell was reset, so there is nothing to
                    // compare.
                    read.checked_sub(old_read)
                        .zip(written.checked_sub(old_written))
                        .unwrap_or((0, 0))
                }
                None => (0, 0),
            };
            if let Some(now) = now {
                counters.insert(found.device.clone(), now);
            }
            drives.push(Drive {
                name: found.name.clone(),
                kind: found.kind,
                used: found.used,
                total: found.total,
                read_per_s: rate(read),
                written_per_s: rate(written),
            });
        }
        self.counters = counters;
        drives
    }

    /// Finds the drives with file systems in use, in the order they are
    /// listed.
    fn search(&self) -> Vec<Found> {
        // The size of every drive by its name, and the drives that hold / and
        // /home.
        let mut sizes: HashMap<String, (u64, u64)> = HashMap::new();
        let mut roots: Vec<String> = Vec::new();
        let mut homes: Vec<String> = Vec::new();
        // The drives of every device seen so far.
        let mut seen: HashMap<String, Vec<String>> = HashMap::new();
        for mount in mount_info(&text(self.root.join("proc/self/mountinfo"))) {
            // One device mounted in several places counts once: the same
            // major:minor, and for btrfs the same source.
            let key = if mount.kind == "btrfs" {
                &mount.source
            } else {
                &mount.numbers
            };
            let is_new = !seen.contains_key(key);
            let drives = seen
                .entry(key.clone())
                .or_insert_with(|| self.drives_under(&mount));
            // Where neither the number nor the source leads to a block
            // device, the mount is no drive, such as tmpfs, a network file
            // system or an overlay. It is never asked for its size, because
            // a network drive can hang.
            if drives.is_empty() {
                continue;
            }
            match mount.point.as_str() {
                "/" => roots.extend_from_slice(drives),
                "/home" => homes.extend_from_slice(drives),
                _ => {}
            }
            if !is_new {
                continue;
            }
            // A file system that lies on several drives shares its size
            // between them.
            let Some((total, used)) = (self.size)(&below(&self.root, &mount.point)) else {
                continue;
            };
            let part = drives.len() as u64;
            for device in drives {
                let size = sizes.entry(device.clone()).or_insert((0, 0));
                size.0 = size.0.saturating_add(used / part);
                size.1 = size.1.saturating_add(total / part);
            }
        }
        // Without a known size there is nothing to show of a drive.
        roots.retain(|device| sizes.contains_key(device));
        homes.retain(|device| sizes.contains_key(device));
        self.listed(sizes, roots, homes)
    }

    /// The device names of the physical drives that a mount lies on.
    fn drives_under(&self, mount: &Mount) -> Vec<String> {
        let folder = self.block_folder(mount);
        let drives = folder.map(|folder| self.drives_of(&folder, LEVELS));
        let drives = drives.into_iter().flatten();
        let physical = drives.filter(|drive| drive.join("device").exists());
        physical
            .filter_map(|drive| Some(drive.file_name()?.to_string_lossy().into_owned()))
            .collect()
    }

    /// The drives in the order they are listed, with their names: the first
    /// by device name that holds `/` is "System", the one that holds `/home`,
    /// if it is another one, is "Home", and the rest follow by device name as
    /// "Drive N", where N is the place in the list from 1.
    fn listed(
        &self,
        sizes: HashMap<String, (u64, u64)>,
        roots: Vec<String>,
        homes: Vec<String>,
    ) -> Vec<Found> {
        let system = roots.into_iter().min();
        let home = homes
            .into_iter()
            .filter(|device| Some(device) != system.as_ref())
            .min();
        let mut rest: Vec<&String> = sizes
            .keys()
            .filter(|device| Some(*device) != system.as_ref() && Some(*device) != home.as_ref())
            .collect();
        rest.sort_unstable();
        let mut names: Vec<(String, String)> = Vec::with_capacity(sizes.len());
        if let Some(device) = system {
            names.push((device, "System".to_string()));
        }
        if let Some(device) = home {
            names.push((device, "Home".to_string()));
        }
        for device in rest {
            names.push((device.clone(), format!("Drive {}", names.len() + 1)));
        }
        let mut found = Vec::with_capacity(names.len());
        for (device, name) in names {
            let (used, total) = sizes.get(&device).copied().unwrap_or((0, 0));
            found.push(Found {
                name,
                kind: self.kind_of(&device),
                device,
                used,
                total,
            });
        }
        found
    }

    /// The folder of the block device of a mount, or `None` where the mount
    /// is no drive.
    fn block_folder(&self, mount: &Mount) -> Option<PathBuf> {
        // By its major:minor, in `/sys/dev/block`, a symlink to its folder.
        let link = self.root.join("sys/dev/block").join(&mount.numbers);
        if let Some(folder) = target(&link) {
            return Some(folder);
        }
        // Btrfs has a major of 0, so its device is found by its source.
        let source = mount.source.strip_prefix("/dev/")?;
        let path = self.root.join("dev").join(source);
        // `/dev/mapper/x` leads to `../dm-0`: the last part of the path, of
        // its target where it is a symlink, names the device.
        let name = fs::read_link(&path)
            .ok()
            .and_then(|target| target.file_name().map(|name| name.to_owned()))
            .or_else(|| path.file_name().map(|name| name.to_owned()))?;
        // The entries of `/sys/class/block` are symlinks too.
        target(&self.root.join("sys/class/block").join(name))
    }

    /// The physical drives behind one block device folder: a folder with a
    /// `partition` file is a partition, and the drive is its parent folder;
    /// the slaves of a device are followed in the same way; anything else is
    /// the drive itself.
    fn drives_of(&self, folder: &Path, levels: usize) -> Vec<PathBuf> {
        if folder.join("partition").exists()
            && let Some(parent) = folder.parent()
        {
            // That can be a RAID, which has slaves itself.
            return self.drives_of(parent, levels);
        }
        if levels > 0 {
            let slaves: Vec<PathBuf> = fs::read_dir(folder.join("slaves"))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| target(&entry.path()))
                .collect();
            if !slaves.is_empty() {
                return slaves
                    .iter()
                    .flat_map(|slave| self.drives_of(slave, levels - 1))
                    .collect();
            }
        }
        vec![folder.to_path_buf()]
    }

    /// Whether a drive spins: `1` in `queue/rotational` is a hard disk, and
    /// everything else, missing included, is a solid state one.
    fn kind_of(&self, device: &str) -> DriveKind {
        let path = self
            .root
            .join("sys/block")
            .join(device)
            .join("queue/rotational");
        if text(path).trim() == "1" {
            DriveKind::Hdd
        } else {
            DriveKind::Ssd
        }
    }
}

/// The folder a symlink points to, below the folder of the link.
fn target(link: &Path) -> Option<PathBuf> {
    Some(link.parent()?.join(fs::read_link(link).ok()?))
}

/// The mount point below the root: `/home` is `root/home`, and `/` is the
/// root itself.
fn below(root: &Path, point: &str) -> PathBuf {
    match point.strip_prefix('/') {
        Some(rest) if !rest.is_empty() => root.join(rest),
        _ => root.to_path_buf(),
    }
}

/// The file systems in use, from the text of mountinfo. Lines that do not
/// make sense are left out.
fn mount_info(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            // The fields before the separator vary in number. The separator is
            // " - ", and no field before it holds a space, for spaces are
            // escaped.
            let (before, after) = line.split_once(" - ")?;
            let fields: Vec<&str> = before.split_ascii_whitespace().collect();
            let numbers = fields.get(2)?;
            let point = unescape(fields.get(4)?);
            let mut rest = after.split_ascii_whitespace();
            Some(Mount {
                numbers: (*numbers).to_string(),
                point,
                kind: rest.next()?.to_string(),
                source: rest.next()?.to_string(),
            })
        })
        .collect()
}

/// The mount point with the escapes of mountinfo decoded, such as `\040` for
/// a space. An escape that is not known stays as it is.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let (escape, tail) = rest.split_at_checked(3).unwrap_or((rest, ""));
        match escape {
            "040" => out.push(' '),
            "011" => out.push('\t'),
            "012" => out.push('\n'),
            "134" => out.push('\\'),
            _ => {
                out.push('\\');
                out.push_str(escape);
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// The sectors read and written of every device in diskstats, by name. Field
/// 3 is the name, field 6 the sectors read and field 10 the sectors written,
/// always of 512 bytes. Lines of nonsense are left out.
fn disk_stats(path: PathBuf) -> HashMap<String, (u64, u64)> {
    text(path)
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_ascii_whitespace().collect();
            Some((
                fields.get(2)?.to_string(),
                (fields.get(5)?.parse().ok()?, fields.get(9)?.parse().ok()?),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A block device folder under `sys/block`. A physical drive has a
    /// `device` entry, which leaves out loop, zram, dm and md.
    fn device(root: &Path, name: &str, rotational: &str, physical: bool) {
        let dir = root.join(format!("sys/block/{name}"));
        std::fs::create_dir_all(dir.join("queue")).unwrap();
        if physical {
            std::fs::create_dir_all(dir.join("device")).unwrap();
        }
        write(
            root,
            &format!("sys/block/{name}/queue/rotational"),
            rotational,
        );
    }

    /// A partition of a drive: a folder with a `partition` file in it.
    fn partition(root: &Path, drive: &str, name: &str) {
        write(root, &format!("sys/block/{drive}/{name}/partition"), "1\n");
    }

    /// A symlink at `link` pointing to `target`, making its folder first.
    fn link(root: &Path, link: &str, target: &str) {
        let path = root.join(link);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(target, path).unwrap();
    }

    /// A made-up PC from the brief: nvme1n1 has three partitions with file
    /// systems on /mnt/WD, /boot/efi and /; nvme0n1 has one on /home; sda is
    /// rotational with two partitions, none mounted; loop0 to loop7 and zram0
    /// are swap.
    fn pc() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "nvme1n1", "0\n", true);
        partition(root.path(), "nvme1n1", "nvme1n1p1");
        partition(root.path(), "nvme1n1", "nvme1n1p2");
        partition(root.path(), "nvme1n1", "nvme1n1p3");
        device(root.path(), "nvme0n1", "0\n", true);
        partition(root.path(), "nvme0n1", "nvme0n1p1");
        device(root.path(), "sda", "1\n", true);
        partition(root.path(), "sda", "sda1");
        partition(root.path(), "sda", "sda2");
        for name in (0..8)
            .map(|n| format!("loop{n}"))
            .chain([String::from("zram0")])
        {
            device(root.path(), &name, "0\n", false);
        }
        for (numbers, folder) in [
            ("259:1", "nvme1n1/nvme1n1p1"),
            ("259:2", "nvme1n1/nvme1n1p2"),
            ("259:3", "nvme1n1/nvme1n1p3"),
            ("259:4", "nvme0n1/nvme0n1p1"),
            ("7:0", "loop0"),
        ] {
            link(
                root.path(),
                &format!("sys/dev/block/{numbers}"),
                &format!("../../block/{folder}"),
            );
        }
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 259:3 / / rw,noatime shared:1 - ext4 /dev/nvme1n1p3 rw\n\
             37 35 259:1 / /mnt/WD rw,relatime - ntfs3 /dev/nvme1n1p1 rw\n\
             38 35 259:2 / /boot/efi rw,relatime - vfat /dev/nvme1n1p2 rw\n\
             39 35 259:4 / /home rw,relatime shared:2 - ext4 /dev/nvme0n1p1 rw\n\
             40 35 0:5 / /proc rw - proc proc rw\n\
             41 35 0:42 / /mnt/net rw - nfs 10.0.0.1:/exports rw\n\
             42 35 7:0 /snap/core / rw - squashfs /dev/loop0 ro\n",
        );
        root
    }

    /// A reader whose sizes come from a map of mount point (relative to the
    /// root, empty for `/`) to total and used. It panics where the brief says
    /// a mount is never to be asked: a network drive can hang.
    fn reader_at(root: &Path, sizes: &[(&str, u64, u64)]) -> DriveReader {
        let root = root.to_path_buf();
        let sizes: Vec<(String, u64, u64)> = sizes
            .iter()
            .map(|(point, total, used)| (point.to_string(), *total, *used))
            .collect();
        let mut reader = DriveReader::at(&root);
        reader.size = Box::new(move |path: &Path| {
            let point = path.strip_prefix(&root).unwrap_or(path);
            if point.to_str().is_some_and(|text| text.contains("net")) {
                panic!("asked the size of a mount that is no drive");
            }
            sizes
                .iter()
                .find(|(known, _, _)| Path::new(known) == point)
                .map(|(_, total, used)| (*total, *used))
        });
        reader
    }

    #[test]
    fn a_real_pc_gives_system_and_home() {
        let root = pc();
        let mut reader = reader_at(
            root.path(),
            &[
                ("", 500_000_000_000, 200_000_000_000),
                ("mnt/WD", 1_000_000_000_000, 400_000_000_000),
                ("boot/efi", 512_000_000, 100_000_000),
                ("home", 1_000_000_000_000, 300_000_000_000),
            ],
        );
        let drives = reader.read(SECOND);
        // Only the two drives with file systems in use: sda has none, and the
        // swap and loop devices are no drives.
        assert_eq!(drives.len(), 2, "{drives:?}");
        // The three file systems of nvme1n1 are added up.
        assert_eq!(drives[0].name, "System");
        assert_eq!(drives[0].kind, DriveKind::Ssd);
        assert_eq!(drives[0].total, 1_500_512_000_000);
        assert_eq!(drives[0].used, 600_100_000_000);
        assert_eq!(drives[0].read_per_s, 0.0);
        assert_eq!(drives[0].written_per_s, 0.0);
        assert_eq!(drives[1].name, "Home");
        assert_eq!(drives[1].total, 1_000_000_000_000);
        assert_eq!(drives[1].used, 300_000_000_000);
    }

    fn mounts(root: &Path, lines: &[&str]) {
        write(root, "proc/self/mountinfo", &lines.join("\n"));
    }

    #[test]
    fn a_drive_keeps_its_name_if_it_is_mounted_elsewhere_first() {
        let root = pc();
        mounts(
            root.path(),
            &[
                "30 1 259:3 /sub /sysroot rw - ext4 /dev/nvme1n1p3 rw",
                "31 1 259:3 / / rw - ext4 /dev/nvme1n1p3 rw",
                "32 1 259:4 /sub /srv rw - ext4 /dev/nvme0n1p1 rw",
                "33 1 259:4 / /home rw - ext4 /dev/nvme0n1p1 rw",
            ],
        );
        let sizes = [("sysroot", 100, 10), ("srv", 100, 10)];
        let drives = reader_at(root.path(), &sizes).read(SECOND);
        let names: Vec<_> = drives.iter().map(|d| (d.name.as_str(), d.total)).collect();
        assert_eq!(names, [("System", 100), ("Home", 100)]);
    }

    #[test]
    fn a_partition_of_a_raid_leads_to_its_drives() {
        let root = pc();
        device(root.path(), "md0", "0\n", false);
        partition(root.path(), "md0", "md0p1");
        link(root.path(), "sys/block/md0/slaves/sda1", "../../sda/sda1");
        let slave = "../../nvme0n1/nvme0n1p1";
        link(root.path(), "sys/block/md0/slaves/nvme0n1p1", slave);
        link(root.path(), "sys/dev/block/259:9", "../../block/md0/md0p1");
        mounts(root.path(), &["31 1 259:9 / /data rw - ext4 /dev/md0p1 rw"]);
        let drives = reader_at(root.path(), &[("data", 100, 10)]).read(SECOND);
        let drives: Vec<_> = drives.iter().map(|d| (d.name.as_str(), d.total)).collect();
        assert_eq!(drives, [("Drive 1", 50), ("Drive 2", 50)]);
    }

    #[test]
    fn a_drive_whose_size_is_not_known_is_left_out() {
        let root = pc();
        let drives = reader_at(root.path(), &[("", 100, 10)]).read(SECOND);
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!((drives[0].name.as_str(), drives[0].total), ("System", 100));
    }

    /// A line of diskstats: field 3 the name, field 6 the sectors read and
    /// field 10 the sectors written.
    fn diskstats(major: u32, minor: u32, name: &str, read: u64, written: u64) -> String {
        format!("{major} {minor} {name} 0 0 {read} 0 0 0 {written} 0 0 0 0 0 0\n")
    }

    #[test]
    fn traffic_since_the_last_call() {
        let root = pc();
        let mut reader = reader_at(root.path(), &[("", 100, 10), ("home", 100, 10)]);
        // The line of the drive itself, not of its partitions.
        write(
            root.path(),
            "proc/diskstats",
            &format!(
                "{}{}",
                diskstats(259, 3, "nvme1n1p3", 700, 700),
                diskstats(259, 0, "nvme1n1", 1000, 2000),
            ),
        );
        // All rates are 0 on the first call, and the partition does not count.
        let drives = reader.read(SECOND);
        assert_eq!(drives[0].read_per_s, 0.0);
        assert_eq!(drives[0].written_per_s, 0.0);
        // The drive read 512 and wrote 512 sectors of 512 bytes in 2 s.
        write(
            root.path(),
            "proc/diskstats",
            &format!(
                "{}{}",
                diskstats(259, 3, "nvme1n1p3", 900, 900),
                diskstats(259, 0, "nvme1n1", 1512, 2512),
            ),
        );
        let drives = reader.read(2 * SECOND);
        assert_eq!(drives[0].read_per_s, 512.0 * 512.0 / 2.0);
        assert_eq!(drives[0].written_per_s, 512.0 * 512.0 / 2.0);
        // A drive without a line of its own reads 0.
        assert_eq!(drives[1].read_per_s, 0.0);
        assert_eq!(drives[1].written_per_s, 0.0);
    }

    #[test]
    fn a_new_drive_or_a_fallen_counter_adds_nothing() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "sda", "1\n", true);
        partition(root.path(), "sda", "sda1");
        link(root.path(), "sys/dev/block/8:1", "../../block/sda/sda1");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 8:1 / / rw - ext4 /dev/sda1 rw\n",
        );
        let mut reader = reader_at(root.path(), &[("", 100, 10)]);
        write(
            root.path(),
            "proc/diskstats",
            &diskstats(8, 0, "sda", 1000, 1000),
        );
        reader.read(SECOND);
        // The counter fell: it was reset, so there is nothing to compare.
        write(
            root.path(),
            "proc/diskstats",
            &diskstats(8, 0, "sda", 10, 10),
        );
        let drives = reader.read(SECOND);
        assert_eq!(drives[0].read_per_s, 0.0);
        assert_eq!(drives[0].written_per_s, 0.0);
        // No elapsed time gives no rate.
        write(
            root.path(),
            "proc/diskstats",
            &diskstats(8, 0, "sda", 2000, 1000),
        );
        let drives = reader.read(Duration::ZERO);
        assert_eq!(drives[0].read_per_s, 0.0);
        assert_eq!(drives[0].written_per_s, 0.0);
        // A new drive has no earlier reading to compare with.
        device(root.path(), "sdb", "0\n", true);
        write(
            root.path(),
            "proc/diskstats",
            &diskstats(8, 16, "sdb", 5000, 5000),
        );
        let drives = reader.read(SECOND);
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].read_per_s, 0.0);
    }

    #[test]
    fn an_hdd_is_recognised_by_its_rotational_queue() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "sda", "1\n", true);
        device(root.path(), "sdb", "0\n", true);
        device(root.path(), "nvme0n1", "nonsense\n", true);
        for (drive, name) in [("sda", "sda1"), ("sdb", "sdb1")] {
            partition(root.path(), drive, name);
        }
        link(root.path(), "sys/dev/block/8:1", "../../block/sda/sda1");
        link(root.path(), "sys/dev/block/8:17", "../../block/sdb/sdb1");
        link(root.path(), "sys/dev/block/259:0", "../../block/nvme0n1");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 8:1 / / rw - ext4 /dev/sda1 rw\n\
             37 35 8:17 / /mnt/x rw - ext4 /dev/sdb1 rw\n\
             38 35 259:0 / /mnt/y rw - xfs /dev/nvme0n1 rw\n",
        );
        let mut reader = reader_at(
            root.path(),
            &[("", 100, 10), ("mnt/x", 100, 10), ("mnt/y", 100, 10)],
        );
        let drives = reader.read(SECOND);
        // By device name: sda, sdb, nvme0n1. The first by name is System.
        let kinds: Vec<_> = drives
            .iter()
            .map(|drive| (drive.name.as_str(), drive.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("System", DriveKind::Hdd),
                ("Drive 2", DriveKind::Ssd),
                ("Drive 3", DriveKind::Ssd),
            ],
            "{drives:?}"
        );
    }

    #[test]
    fn one_device_mounted_in_several_places_counts_once() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "nvme0n1", "0\n", true);
        partition(root.path(), "nvme0n1", "nvme0n1p1");
        link(
            root.path(),
            "sys/dev/block/259:1",
            "../../block/nvme0n1/nvme0n1p1",
        );
        write(
            root.path(),
            "proc/self/mountinfo",
            // The same device at / and again at /mnt/bind: a bind mount.
            "36 35 259:1 / / rw - ext4 /dev/nvme0n1p1 rw\n\
             37 35 259:1 / /mnt/bind rw - ext4 /dev/nvme0n1p1 rw\n",
        );
        let mut reader = reader_at(root.path(), &[("", 1000, 400), ("mnt/bind", 9999, 9999)]);
        let drives = reader.read(SECOND);
        assert_eq!(drives.len(), 1, "{drives:?}");
        // The size of the first mount counts once; the second is not asked.
        assert_eq!((drives[0].total, drives[0].used), (1000, 400));
        assert_eq!(drives[0].name, "System");
    }

    #[test]
    fn btrfs_subvolumes_count_once_but_other_file_systems_do_not() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "nvme0n1", "0\n", true);
        partition(root.path(), "nvme0n1", "nvme0n1p3");
        device(root.path(), "sda", "1\n", true);
        partition(root.path(), "sda", "sda1");
        // Btrfs has a major of 0, so its devices are found by their source.
        link(
            root.path(),
            "sys/class/block/nvme0n1p3",
            "../../block/nvme0n1/nvme0n1p3",
        );
        link(root.path(), "sys/class/block/sda1", "../../block/sda/sda1");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 0:35 / / rw - btrfs /dev/nvme0n1p3 rw\n\
             37 35 0:36 /home /home rw - btrfs /dev/nvme0n1p3 rw\n\
             38 35 0:37 / /mnt/b rw - btrfs /dev/sda1 rw\n",
        );
        let mut reader = reader_at(
            root.path(),
            &[("", 1000, 400), ("home", 9999, 9999), ("mnt/b", 500, 50)],
        );
        let drives = reader.read(SECOND);
        // The two subvolumes of one file system count once; the file system
        // on sda is another one.
        let names: Vec<_> = drives.iter().map(|drive| drive.name.as_str()).collect();
        assert_eq!(names, ["System", "Drive 2"], "{drives:?}");
        assert_eq!((drives[0].total, drives[0].used), (1000, 400));
        assert_eq!((drives[1].total, drives[1].used), (500, 50));
    }

    #[test]
    fn a_file_system_on_several_drives_shares_its_size() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "sda", "1\n", true);
        device(root.path(), "sdb", "1\n", true);
        partition(root.path(), "sda", "sda3");
        partition(root.path(), "sdb", "sdb3");
        // A device mapper folder with slaves: the mounted device is dm-0.
        fs::create_dir_all(root.path().join("sys/block/dm-0/slaves")).unwrap();
        link(root.path(), "sys/block/dm-0/slaves/sda3", "../../sda/sda3");
        link(root.path(), "sys/block/dm-0/slaves/sdb3", "../../sdb/sdb3");
        // The mount is found by its source: /dev/mapper/root leads to dm-0.
        fs::create_dir_all(root.path().join("dev/mapper")).unwrap();
        symlink("../dm-0", root.path().join("dev/mapper/root")).unwrap();
        link(root.path(), "sys/class/block/dm-0", "../../block/dm-0");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 253:0 / / rw - ext4 /dev/mapper/root rw\n",
        );
        let mut reader = reader_at(root.path(), &[("", 1000, 400)]);
        let drives = reader.read(SECOND);
        // Each drive gets an equal part of the one file system.
        let totals: Vec<_> = drives
            .iter()
            .map(|drive| (drive.name.as_str(), drive.total, drive.used, drive.kind))
            .collect();
        assert_eq!(
            totals,
            [
                ("System", 500, 200, DriveKind::Hdd),
                ("Drive 2", 500, 200, DriveKind::Hdd),
            ],
            "{drives:?}"
        );
    }

    #[test]
    fn slaves_are_followed_at_most_eight_levels_deep() {
        for (chain, found) in [(8, true), (9, false)] {
            let root = tempfile::tempdir().unwrap();
            device(root.path(), "sda", "1\n", true);
            partition(root.path(), "sda", "sda1");
            // Devices dm1 to dm{chain}, each with the next below it, and the
            // lowest one above the partition sda1.
            for level in 1..=chain {
                fs::create_dir_all(root.path().join(format!("sys/block/dm{level}/slaves")))
                    .unwrap();
                let below = if level == 1 {
                    "../../sda/sda1".to_string()
                } else {
                    format!("../../dm{}", level - 1)
                };
                link(
                    root.path(),
                    &format!("sys/block/dm{level}/slaves/dm{}", level - 1),
                    &below,
                );
            }
            link(
                root.path(),
                "sys/dev/block/253:0",
                &format!("../../block/dm{chain}"),
            );
            write(
                root.path(),
                "proc/self/mountinfo",
                "36 35 253:0 / / rw - ext4 /dev/mapper/x rw\n",
            );
            let mut reader = reader_at(root.path(), &[("", 1000, 400)]);
            let drives = reader.read(SECOND);
            assert_eq!(drives.is_empty(), !found, "chain of {chain}: {drives:?}");
        }
    }

    #[test]
    fn a_whole_disk_can_hold_a_file_system() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "sda", "1\n", true);
        link(root.path(), "sys/dev/block/8:0", "../../block/sda");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 8:0 / / rw - xfs /dev/sda rw\n",
        );
        let mut reader = reader_at(root.path(), &[("", 1000, 400)]);
        let drives = reader.read(SECOND);
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!(drives[0].name, "System");
        assert_eq!(drives[0].kind, DriveKind::Hdd);
    }

    #[test]
    fn a_mount_point_with_an_escaped_space_is_found() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "sda", "1\n", true);
        partition(root.path(), "sda", "sda1");
        link(root.path(), "sys/dev/block/8:1", "../../block/sda/sda1");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 8:1 /mnt/a\\040b /mnt/a\\040b rw - ext4 /dev/sda1 rw\n",
        );
        let mut reader = reader_at(
            root.path(),
            &[("mnt/a b", 1000, 400), ("mnt/a\\040b", 9, 9)],
        );
        let drives = reader.read(SECOND);
        assert_eq!(drives.len(), 1, "{drives:?}");
        // The escape is decoded for the mount point below the root.
        assert_eq!((drives[0].total, drives[0].used), (1000, 400));
    }

    /// A drive that appears is seen only after the time given.
    #[test]
    fn drives_are_searched_rarely() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = reader_at(root.path(), &[("", 100, 10)]);
        // The first call looks, and finds no drive.
        assert!(reader.read(SECOND).is_empty());
        // A drive appears, but the search is not due again, and diskstats is
        // unchanged.
        device(root.path(), "sda", "1\n", true);
        partition(root.path(), "sda", "sda1");
        link(root.path(), "sys/dev/block/8:1", "../../block/sda/sda1");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 8:1 / / rw - ext4 /dev/sda1 rw\n",
        );
        assert!(reader.read(SECOND).is_empty());
        assert!(reader.read(28 * SECOND).is_empty());
        // After 30 s of elapsed it is found.
        let drives = reader.read(SECOND);
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!(drives[0].name, "System");
    }

    #[test]
    fn a_change_in_diskstats_searches_at_once() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = reader_at(root.path(), &[("", 1000, 400)]);
        assert!(reader.read(SECOND).is_empty());
        // A drive and its line in diskstats appear at once.
        device(root.path(), "sda", "1\n", true);
        partition(root.path(), "sda", "sda1");
        link(root.path(), "sys/dev/block/8:1", "../../block/sda/sda1");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 8:1 / / rw - ext4 /dev/sda1 rw\n",
        );
        write(
            root.path(),
            "proc/diskstats",
            &diskstats(8, 0, "sda", 100, 100),
        );
        // The set of names changed, so the drives are looked for at once.
        let drives = reader.read(SECOND);
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!((drives[0].total, drives[0].used), (1000, 400));
    }

    #[test]
    fn an_empty_root_gives_no_drives() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = reader_at(root.path(), &[]);
        assert!(reader.read(SECOND).is_empty());
        assert!(reader.read(SECOND).is_empty());
    }

    #[test]
    fn nonsense_files_give_no_drives() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "proc/self/mountinfo",
            "nonsense\n\
             \n\
             -\n\
             - \n\
             36 35\n\
             36 35 259:3\n\
             36 35 259:3 / / rw - ext4\n\
             36 35 259:3 / /mnt/x / rw - ext4 /dev/x\n",
        );
        write(
            root.path(),
            "proc/diskstats",
            "garbage\n1\n1 2 x\n1 2 x y z a b c d e\n",
        );
        write(root.path(), "sys/block/junk/queue/rotational", "nonsense\n");
        let mut reader = reader_at(root.path(), &[]);
        assert!(reader.read(SECOND).is_empty());
        assert!(reader.read(SECOND).is_empty());
    }

    #[test]
    fn nothing_private_leaves() {
        const MARKER: &str = "MARKER-7f3a";
        let root = tempfile::tempdir().unwrap();
        // The marker stands for everything private: a device name, a mount
        // point, a serial and a label.
        let name = format!("sda{MARKER}");
        device(root.path(), &name, &format!("{MARKER}\n"), true);
        partition(root.path(), &name, &format!("{name}p1"));
        link(
            root.path(),
            "sys/dev/block/8:1",
            &format!("../../block/{name}/{name}p1"),
        );
        write(
            root.path(),
            "proc/self/mountinfo",
            &format!("36 35 8:1 / /mnt/{MARKER} rw - ext4 /dev/{name}p1 rw\n"),
        );
        write(
            root.path(),
            "proc/diskstats",
            &diskstats(8, 0, &name, 100, 100),
        );
        write(root.path(), &format!("sys/block/{name}/serial"), MARKER);
        let mut reader = reader_at(root.path(), &[(&format!("mnt/{MARKER}"), 1000, 400)]);
        let drives = reader.read(SECOND);
        // The drive is named by its place, never by its name or its path.
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].name, "Drive 1");
        assert_eq!(drives[0].kind, DriveKind::Ssd);
        assert!(!format!("{drives:?}").contains(MARKER), "{drives:?}");
    }

    #[test]
    fn a_container_without_a_root_drive_still_names_home() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "sda", "1\n", true);
        device(root.path(), "sdb", "0\n", true);
        partition(root.path(), "sda", "sda1");
        partition(root.path(), "sdb", "sdb1");
        link(root.path(), "sys/dev/block/8:1", "../../block/sda/sda1");
        link(root.path(), "sys/dev/block/8:17", "../../block/sdb/sdb1");
        write(
            root.path(),
            "proc/self/mountinfo",
            "36 35 8:1 / /home rw - ext4 /dev/sda1 rw\n\
             37 35 8:17 / /mnt/x rw - ext4 /dev/sdb1 rw\n",
        );
        let mut reader = reader_at(root.path(), &[("home", 100, 10), ("mnt/x", 100, 10)]);
        let drives = reader.read(SECOND);
        // Without a drive for / all of them are Drive N, but for Home.
        let names: Vec<_> = drives.iter().map(|drive| drive.name.as_str()).collect();
        assert_eq!(names, ["Home", "Drive 2"], "{drives:?}");
    }

    #[test]
    fn the_default_size_function_asks_statvfs() {
        let root = tempfile::tempdir().unwrap();
        let reader = DriveReader::at(root.path());
        // The real file system of the folder is asked by the default.
        let (total, used) = (reader.size)(root.path()).unwrap();
        assert!(total > 0, "{total}");
        assert!(used <= total, "{used} > {total}");
    }
}
