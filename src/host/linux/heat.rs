//! How warm the processor is, and whether it slowed itself down to cool off.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::machine::text;
use crate::model::CpuHeat;

/// How long since the last search before the inputs are looked for again,
/// where there were none or one stopped working.
const SEARCH_EVERY: Duration = Duration::from_secs(60);

/// One temperature input of the processor.
struct Input {
    /// The hwmon folder it was found in.
    folder: String,
    /// The chip it belongs to, such as `coretemp`.
    chip: String,
    /// Its label, such as `Tdie`. Never shown.
    label: String,
    /// The file that holds the temperature in thousandths of a degree.
    path: PathBuf,
}

/// What one temperature input says.
enum Outcome {
    /// A known temperature in whole degrees.
    Degrees(u32),
    /// A value that is not known: under 1 or over 150 degrees.
    Unknown,
    /// The file could not be read.
    Broken,
}

/// Reads the heat of the processor. It keeps the inputs and the throttle
/// files of the last search, and the last throttle sum.
pub struct HeatReader {
    /// The folder that holds `sys`.
    root: PathBuf,
    /// The temperature inputs of the last search.
    inputs: Vec<Input>,
    /// One throttle file per package, of the last search.
    throttles: Vec<PathBuf>,
    /// The time since the last search. `None` before the first.
    since: Option<Duration>,
    /// Whether an input of the last reading could not be read.
    broken: bool,
    /// The sum of the throttle counters of the last call.
    count: Option<u64>,
}

impl Default for HeatReader {
    fn default() -> Self {
        Self::new()
    }
}

impl HeatReader {
    pub fn new() -> Self {
        Self::at(Path::new("/"))
    }

    fn at(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            inputs: Vec::new(),
            throttles: Vec::new(),
            since: None,
            broken: false,
            count: None,
        }
    }

    /// The temperature of the processor, and whether it slowed since the last
    /// call.
    pub fn read(&mut self, elapsed: Duration) -> CpuHeat {
        self.since = self.since.map(|time| time.saturating_add(elapsed));
        // The paths of the inputs are looked for again after 60 s of elapsed
        // if there were none or if one stopped working.
        let due = self.since.is_none_or(|time| time >= SEARCH_EVERY);
        if due && (self.inputs.is_empty() || self.broken) {
            self.since = Some(Duration::ZERO);
            self.inputs = self.find_inputs();
            self.throttles = self.find_throttles();
            self.broken = false;
        }
        let temperature_c = self.temperature();
        let slowed = self.slowed();
        CpuHeat {
            temperature_c,
            slowed,
        }
    }

    /// The temperature of the processor in whole degrees, or `None` where the
    /// PC does not report one. The first rule that gives a value wins.
    fn temperature(&mut self) -> Option<u32> {
        let mut broken = false;
        // coretemp: the inputs labelled `Package id <n>`, the highest over
        // all such folders.
        let coretemp: Vec<&Input> = self
            .inputs
            .iter()
            .filter(|input| input.chip == "coretemp")
            .collect();
        let (value, bad) = highest(&coretemp);
        broken |= bad;
        if value.is_some() {
            self.broken = broken;
            return value;
        }
        // k10temp or zenpower: the input labelled `Tdie`, or else `Tctl`; the
        // highest over all such folders.
        let amd: Vec<&Input> = self
            .inputs
            .iter()
            .filter(|input| input.chip == "k10temp" || input.chip == "zenpower")
            .collect();
        if !amd.is_empty() {
            let mut folders: Vec<&str> = amd.iter().map(|input| input.folder.as_str()).collect();
            folders.sort_unstable();
            folders.dedup();
            let mut best: Option<u32> = None;
            for folder in folders {
                let chosen = |label: &str| {
                    amd.iter()
                        .copied()
                        .filter(|input| input.folder == folder && input.label == label)
                        .collect::<Vec<_>>()
                };
                let inputs = chosen("Tdie");
                let inputs = if inputs.is_empty() {
                    chosen("Tctl")
                } else {
                    inputs
                };
                let (value, bad) = highest(&inputs);
                broken |= bad;
                if let Some(value) = value {
                    best = Some(best.map_or(value, |old| old.max(value)));
                }
            }
            if best.is_some() {
                self.broken = broken;
                return best;
            }
        }
        // cpu_thermal or soc_thermal (ARM boards): `temp1_input`.
        let board: Vec<&Input> = self
            .inputs
            .iter()
            .filter(|input| input.chip == "cpu_thermal" || input.chip == "soc_thermal")
            .collect();
        let (value, bad) = highest(&board);
        broken |= bad;
        self.broken = broken;
        value
    }

    /// Whether the processor slowed itself down since the last call: the sum
    /// of the throttle counters is higher than then. False on the first call,
    /// if it fell, and where there are no such files.
    fn slowed(&mut self) -> bool {
        let sum: u64 = self
            .throttles
            .iter()
            .map(|path| text(path.clone()).trim().parse().unwrap_or(0))
            .sum();
        let slowed = self.count.is_some_and(|before| sum > before);
        self.count = Some(sum);
        slowed
    }

    /// The temperature inputs of the chips that tell of the processor. Only
    /// the inputs the rules look for are kept.
    fn find_inputs(&self) -> Vec<Input> {
        let mut inputs = Vec::new();
        for folder in fs::read_dir(self.root.join("sys/class/hwmon"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = folder.path();
            // Folders `hwmon*` with a `name` file, of a chip of the
            // processor.
            let name = folder.file_name().to_string_lossy().into_owned();
            if !name.starts_with("hwmon") {
                continue;
            }
            let chip = text(path.join("name")).trim().to_string();
            if !matches!(
                chip.as_str(),
                "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "soc_thermal"
            ) {
                continue;
            }
            for entry in fs::read_dir(&path).into_iter().flatten().flatten() {
                // `tempN_input`, with a `tempN_label` that may be missing.
                let Some(number) = entry
                    .file_name()
                    .to_string_lossy()
                    .strip_prefix("temp")
                    .and_then(|rest| rest.strip_suffix("_input"))
                    .and_then(|digits| digits.parse::<u32>().ok())
                else {
                    continue;
                };
                let label = text(path.join(format!("temp{number}_label")))
                    .trim()
                    .to_string();
                let wanted = match chip.as_str() {
                    "coretemp" => label.starts_with("Package id "),
                    "k10temp" | "zenpower" => label == "Tdie" || label == "Tctl",
                    _ => number == 1,
                };
                if wanted {
                    inputs.push(Input {
                        folder: name.clone(),
                        chip: chip.clone(),
                        label,
                        path: entry.path(),
                    });
                }
            }
        }
        // In a known order, so that the readings do not depend on the folder.
        inputs.sort_unstable_by(|a, b| (&a.folder, &a.path).cmp(&(&b.folder, &b.path)));
        inputs
    }

    /// One throttle file per package: the counter of the lowest-numbered
    /// processor of each package, read only once per package.
    fn find_throttles(&self) -> Vec<PathBuf> {
        let mut packages: HashMap<u32, usize> = HashMap::new();
        for entry in fs::read_dir(self.root.join("sys/devices/system/cpu"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Some(cpu) = entry
                .file_name()
                .to_string_lossy()
                .strip_prefix("cpu")
                .and_then(|number| number.parse::<usize>().ok())
            else {
                continue;
            };
            let Ok(package) = text(entry.path().join("topology/physical_package_id"))
                .trim()
                .parse::<u32>()
            else {
                continue;
            };
            packages
                .entry(package)
                .and_modify(|lowest| *lowest = (*lowest).min(cpu))
                .or_insert(cpu);
        }
        let mut lowest: Vec<usize> = packages.values().copied().collect();
        lowest.sort_unstable();
        lowest
            .into_iter()
            .map(|cpu| {
                self.root.join(format!(
                    "sys/devices/system/cpu/cpu{cpu}/thermal_throttle/package_throttle_count"
                ))
            })
            .collect()
    }
}

/// The highest known value among the inputs, and whether one could not be
/// read at all.
fn highest(inputs: &[&Input]) -> (Option<u32>, bool) {
    let mut best: Option<u32> = None;
    let mut broken = false;
    for input in inputs {
        match read_input(input) {
            Outcome::Degrees(degrees) => {
                best = Some(best.map_or(degrees, |old| old.max(degrees)));
            }
            Outcome::Unknown => {}
            Outcome::Broken => broken = true,
        }
    }
    (best, broken)
}

/// What one input says, in thousandths of a degree rounded to whole degrees.
fn read_input(input: &Input) -> Outcome {
    let Ok(raw) = text(input.path.clone()).trim().parse::<u64>() else {
        return Outcome::Broken;
    };
    // Under 1 or over 150 degrees is not known.
    if !(1_000..=150_000).contains(&raw) {
        return Outcome::Unknown;
    }
    Outcome::Degrees(((raw + 500) / 1000) as u32)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// An hwmon folder of a chip with temperature inputs: a number, a label
    /// that may be missing, and a value in thousandths of a degree.
    fn hwmon(root: &Path, name: &str, chip: &str, inputs: &[(&str, Option<&str>, &str)]) {
        let dir = format!("sys/class/hwmon/{name}");
        write(root, &format!("{dir}/name"), chip);
        for (number, label, value) in inputs {
            write(root, &format!("{dir}/temp{number}_input"), value);
            if let Some(label) = label {
                write(root, &format!("{dir}/temp{number}_label"), label);
            }
        }
    }

    /// A processor thread with a package and, where given, a throttle
    /// counter.
    fn cpu(root: &Path, number: usize, package: usize, throttled: Option<u64>) {
        write(
            root,
            &format!("sys/devices/system/cpu/cpu{number}/topology/physical_package_id"),
            &format!("{package}\n"),
        );
        if let Some(count) = throttled {
            write(
                root,
                &format!(
                    "sys/devices/system/cpu/cpu{number}/thermal_throttle/package_throttle_count"
                ),
                &format!("{count}\n"),
            );
        }
    }

    #[test]
    fn the_hottest_package_of_coretemp_is_taken() {
        let root = tempfile::tempdir().unwrap();
        hwmon(
            root.path(),
            "hwmon0",
            "coretemp",
            &[
                ("1", Some("Package id 0"), "45123\n"),
                ("2", Some("Package id 1"), "52000\n"),
            ],
        );
        hwmon(
            root.path(),
            "hwmon2",
            "coretemp",
            &[("1", Some("Package id 0"), "61000\n")],
        );
        let mut reader = HeatReader::at(root.path());
        // The highest over all such folders, rounded to whole degrees.
        assert_eq!(reader.read(SECOND).temperature_c, Some(61));
    }

    #[test]
    fn amd_prefers_tdie_over_tctl_and_takes_the_highest() {
        let root = tempfile::tempdir().unwrap();
        hwmon(
            root.path(),
            "hwmon0",
            "k10temp",
            &[
                ("1", Some("Tctl"), "60000\n"),
                ("2", Some("Tdie"), "45000\n"),
            ],
        );
        hwmon(
            root.path(),
            "hwmon1",
            "zenpower",
            &[("1", Some("Tctl"), "55000\n")],
        );
        let mut reader = HeatReader::at(root.path());
        // The first folder gives its Tdie, not its higher Tctl; the highest
        // over both folders wins.
        assert_eq!(reader.read(SECOND).temperature_c, Some(55));
    }

    #[test]
    fn arm_boards_take_their_first_input() {
        let root = tempfile::tempdir().unwrap();
        hwmon(
            root.path(),
            "hwmon0",
            "cpu_thermal",
            &[("1", None, "42000\n"), ("2", None, "99000\n")],
        );
        let mut reader = HeatReader::at(root.path());
        // Only temp1_input, and the label may be missing.
        assert_eq!(reader.read(SECOND).temperature_c, Some(42));
    }

    #[test]
    fn other_sensors_are_not_the_processor() {
        let root = tempfile::tempdir().unwrap();
        hwmon(root.path(), "hwmon0", "nvme", &[("1", None, "45000\n")]);
        hwmon(root.path(), "hwmon1", "spd5118", &[("1", None, "34000\n")]);
        hwmon(root.path(), "hwmon2", "iwlwifi", &[("1", None, "50000\n")]);
        hwmon(root.path(), "hwmon3", "acpitz", &[("1", None, "35000\n")]);
        // A folder that is not `hwmon*` is no sensor folder either.
        hwmon(
            root.path(),
            "junk0",
            "coretemp",
            &[("1", Some("Package id 0"), "99000\n")],
        );
        // Without a name file it is no chip.
        write(root.path(), "sys/class/hwmon/hwmon4/temp1_input", "45000\n");
        let mut reader = HeatReader::at(root.path());
        assert_eq!(reader.read(SECOND).temperature_c, None);
    }

    #[test]
    fn values_under_one_or_over_150_degrees_are_not_known() {
        let root = tempfile::tempdir().unwrap();
        hwmon(
            root.path(),
            "hwmon0",
            "coretemp",
            &[
                ("1", Some("Package id 0"), "999\n"),
                ("2", Some("Package id 1"), "150001\n"),
            ],
        );
        let mut reader = HeatReader::at(root.path());
        assert_eq!(reader.read(SECOND).temperature_c, None);
        // At the edges the values are known.
        write(root.path(), "sys/class/hwmon/hwmon0/temp1_input", "1000\n");
        write(
            root.path(),
            "sys/class/hwmon/hwmon0/temp2_input",
            "150000\n",
        );
        assert_eq!(reader.read(SECOND).temperature_c, Some(150));
    }

    #[test]
    fn degrees_are_rounded_to_whole_numbers() {
        let root = tempfile::tempdir().unwrap();
        hwmon(
            root.path(),
            "hwmon0",
            "soc_thermal",
            &[("1", None, "45499\n")],
        );
        let mut reader = HeatReader::at(root.path());
        assert_eq!(reader.read(SECOND).temperature_c, Some(45));
        write(root.path(), "sys/class/hwmon/hwmon0/temp1_input", "45500\n");
        assert_eq!(reader.read(SECOND).temperature_c, Some(46));
    }

    #[test]
    fn slowing_is_told_from_the_throttle_counters() {
        let root = tempfile::tempdir().unwrap();
        cpu(root.path(), 0, 0, Some(0));
        // Thread 1 is a sibling in the same package.
        cpu(root.path(), 1, 0, Some(0));
        cpu(root.path(), 2, 1, Some(5));
        let mut reader = HeatReader::at(root.path());
        // False on the first call.
        assert!(!reader.read(SECOND).slowed);
        // Higher than at the last call: it slowed.
        write(
            root.path(),
            "sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_count",
            "3\n",
        );
        write(
            root.path(),
            "sys/devices/system/cpu/cpu2/thermal_throttle/package_throttle_count",
            "7\n",
        );
        assert!(reader.read(SECOND).slowed);
        // Each counter is read only once per package: the higher one of the
        // sibling does not count.
        write(
            root.path(),
            "sys/devices/system/cpu/cpu1/thermal_throttle/package_throttle_count",
            "100\n",
        );
        assert!(!reader.read(SECOND).slowed);
        // A sum that fell was reset: false.
        write(
            root.path(),
            "sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_count",
            "1\n",
        );
        assert!(!reader.read(SECOND).slowed);
    }

    #[test]
    fn without_throttle_files_there_is_no_slowing() {
        let root = tempfile::tempdir().unwrap();
        hwmon(
            root.path(),
            "hwmon0",
            "coretemp",
            &[("1", Some("Package id 0"), "50000\n")],
        );
        let mut reader = HeatReader::at(root.path());
        assert_eq!(reader.read(SECOND).temperature_c, Some(50));
        assert!(!reader.read(SECOND).slowed);
    }

    /// A sensor that appears is seen only after the time given.
    #[test]
    fn sensors_are_searched_rarely() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = HeatReader::at(root.path());
        // No sensor at all on the first call.
        assert_eq!(reader.read(SECOND).temperature_c, None);
        // A coretemp appears.
        hwmon(
            root.path(),
            "hwmon0",
            "coretemp",
            &[("1", Some("Package id 0"), "50000\n")],
        );
        assert_eq!(reader.read(SECOND).temperature_c, None);
        assert_eq!(reader.read(58 * SECOND).temperature_c, None);
        // After 60 s of elapsed it is found.
        assert_eq!(reader.read(2 * SECOND).temperature_c, Some(50));
    }

    #[test]
    fn a_sensor_that_stopped_working_is_looked_for_again() {
        let root = tempfile::tempdir().unwrap();
        hwmon(
            root.path(),
            "hwmon0",
            "coretemp",
            &[("1", Some("Package id 0"), "50000\n")],
        );
        let mut reader = HeatReader::at(root.path());
        assert_eq!(reader.read(SECOND).temperature_c, Some(50));
        // The sensor goes away, and another one takes its place.
        std::fs::remove_dir_all(root.path().join("sys/class/hwmon/hwmon0")).unwrap();
        hwmon(
            root.path(),
            "hwmon5",
            "coretemp",
            &[("1", Some("Package id 0"), "70000\n")],
        );
        // Until the next search the new sensor is not known.
        assert_eq!(reader.read(SECOND).temperature_c, None);
        assert_eq!(reader.read(58 * SECOND).temperature_c, None);
        assert_eq!(reader.read(2 * SECOND).temperature_c, Some(70));
    }

    #[test]
    fn an_empty_root_gives_no_heat() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = HeatReader::at(root.path());
        let nothing = CpuHeat {
            temperature_c: None,
            slowed: false,
        };
        assert_eq!(reader.read(SECOND), nothing);
        assert_eq!(reader.read(SECOND), nothing);
    }

    #[test]
    fn nonsense_files_give_no_heat() {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "sys/class/hwmon/hwmon0/name", "nonsense\n");
        write(root.path(), "sys/class/hwmon/hwmon1/name", "coretemp\n");
        write(
            root.path(),
            "sys/class/hwmon/hwmon1/temp1_label",
            "Package id 0\n",
        );
        write(
            root.path(),
            "sys/class/hwmon/hwmon1/temp1_input",
            "nonsense\n",
        );
        write(
            root.path(),
            "sys/class/hwmon/hwmon1/temp2_label",
            "Package id 1\n",
        );
        write(root.path(), "sys/class/hwmon/hwmon1/temp2_input", "\n");
        write(root.path(), "sys/class/hwmon/hwmon1/tempx_input", "50000\n");
        write(
            root.path(),
            "sys/devices/system/cpu/cpu0/topology/physical_package_id",
            "nonsense\n",
        );
        write(
            root.path(),
            "sys/devices/system/cpu/notacpu/thermal_throttle/package_throttle_count",
            "5\n",
        );
        let mut reader = HeatReader::at(root.path());
        assert_eq!(
            reader.read(SECOND),
            CpuHeat {
                temperature_c: None,
                slowed: false,
            }
        );
    }

    #[test]
    fn nothing_private_leaves() {
        const MARKER: &str = "MARKER-7f3a";
        let root = tempfile::tempdir().unwrap();
        // The marker stands for everything private: a folder name and a
        // label.
        hwmon(
            root.path(),
            &format!("hwmon{MARKER}"),
            "coretemp",
            &[("1", Some(&format!("Package id {MARKER}")), "50000\n")],
        );
        let mut reader = HeatReader::at(root.path());
        let heat = reader.read(SECOND);
        assert_eq!(heat.temperature_c, Some(50));
        assert!(!format!("{heat:?}").contains(MARKER), "{heat:?}");
    }
}
