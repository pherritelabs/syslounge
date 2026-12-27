//! NVIDIA cards, read through the driver's own library.
//!
//! The library is loaded while running, so the program also builds and starts
//! where there is none. Only functions that read are called.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::enums::device::UsedGpuMemory;
use nvml_wrapper::error::NvmlError;
use nvml_wrapper::struct_wrappers::device::{
    MemoryInfo, ProcessInfo, ProcessUtilizationSample, Utilization,
};
use nvml_wrapper::{Device, Nvml};

use nvml_wrapper_sys::bindings::{
    nvmlDevice_t, nvmlProcessInfo_t, nvmlProcessUtilizationSample_t, nvmlReturn_enum_NVML_SUCCESS,
    nvmlReturn_t,
};

use super::{GpuCard, GpuProgram, GpuSource};
use crate::host::nvidia_driver_is_ready;

/// The driver installs this name. The one without a number exists only with
/// developer packages.
const LIBRARY: &str = "libnvidia-ml.so.1";

/// After a longer pause, samples may be from long ago.
const LONGEST_GAP: Duration = Duration::from_secs(15);

/// Reads the NVIDIA cards. `None` without a card, or if the driver is not
/// loaded. It may be loaded later, so a caller can try again now and then, but
/// not at every reading.
///
/// Known limits:
/// - A card added later is not seen.
/// - Reading once a second may keep the second card of a laptop awake, which has
///   not been tested.
/// - Older drivers lack the newer calls for programs and memory. Their cards
///   show no programs, or 0 memory.
pub fn nvidia() -> Option<Box<dyn GpuSource>> {
    if !nvidia_driver_is_ready() {
        return None;
    }
    let nvidia = Nvidia::open(LIBRARY)?;
    Some(Box::new(nvidia))
}

type Answer<T> = Result<T, NvmlError>;

/// Gives the programs on a card: the card, their number and room for them.
type ListPrograms =
    unsafe extern "C" fn(nvmlDevice_t, *mut u32, *mut nvmlProcessInfo_t) -> nvmlReturn_t;

/// How many programs or samples there is room for at first, and how much more
/// than the driver wants if that is too little.
const ROOM: u32 = 128;
/// No card has more programs than this.
const MOST_ROOM: u32 = 65_536;
/// How often to ask for a list that keeps growing.
const TRIES: usize = 3;

struct Nvidia {
    nvml: Nvml,
    /// Which samples were counted, by card.
    counted: Vec<Option<Counted>>,
}

/// The newest sample at the time of a reading.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Counted {
    at: Instant,
    /// Microseconds since 1970. 0 if there was no sample yet.
    newest: u64,
}

/// Everything the driver said about one card.
struct Answers {
    name: Answer<String>,
    load: Answer<Utilization>,
    memory: Answer<MemoryInfo>,
    temperature: Answer<u32>,
    milliwatts: Answer<u32>,
    /// Programs that draw, and programs that compute. Many do both.
    graphics: Answer<Vec<ProcessInfo>>,
    compute: Answer<Vec<ProcessInfo>>,
}

impl Nvidia {
    fn open(library: &str) -> Option<Self> {
        let nvml = Nvml::builder().lib_path(library.as_ref()).init().ok()?;
        let cards = nvml.device_count().ok().filter(|&cards| cards > 0)?;
        Some(Self {
            nvml,
            counted: vec![None; cards as usize],
        })
    }
}

impl GpuSource for Nvidia {
    fn read(&mut self) -> Vec<GpuCard> {
        let Self { nvml, counted } = self;
        let cards = (0..).zip(counted);
        cards
            .filter_map(|(index, counted)| read_card(nvml, index, counted))
            .collect()
    }
}

/// `None` if the card does not answer.
fn read_card(nvml: &Nvml, index: u32, counted: &mut Option<Counted>) -> Option<GpuCard> {
    let device = nvml.device_by_index(index).ok()?;
    let ask = |since| samples(nvml, &device, since);
    let loads = program_loads(counted, Instant::now(), clock, ask);
    let answers = Answers {
        name: device.name(),
        load: device.utilization_rates(),
        memory: device.memory_info(),
        temperature: device.temperature(TemperatureSensor::Gpu),
        milliwatts: device.power_usage(),
        graphics: programs(
            &device,
            &nvml.lib().nvmlDeviceGetGraphicsRunningProcesses_v3,
        ),
        compute: programs(&device, &nvml.lib().nvmlDeviceGetComputeRunningProcesses_v3),
    };
    card(answers, &loads)
}

/// The load of each program at several moments after `since`, or all that the
/// driver still has.
fn samples(
    nvml: &Nvml,
    device: &Device,
    since: Option<u64>,
) -> Answer<Vec<ProcessUtilizationSample>> {
    let function = nvml.lib().nvmlDeviceGetProcessUtilization.as_ref();
    let function = function.map_err(|_| NvmlError::NotSupported)?;
    let empty = nvmlProcessUtilizationSample_t {
        pid: 0,
        timeStamp: 0,
        smUtil: 0,
        memUtil: 0,
        encUtil: 0,
        decUtil: 0,
    };
    // SAFETY: the handle belongs to `device`, which lives as long as the library
    // is loaded. The driver writes at most `count` samples, and `list` sets that
    // to the length of `room`.
    let ask = |room: &mut [_], count: &mut u32| unsafe {
        function(
            device.handle(),
            room.as_mut_ptr(),
            count,
            since.unwrap_or(0),
        )
    };
    Ok(list(empty, ask)?.into_iter().map(Into::into).collect())
}

/// The programs on a card, from one of the driver's two functions for them.
fn programs<E>(device: &Device, function: &Result<ListPrograms, E>) -> Answer<Vec<ProcessInfo>> {
    let function = function.as_ref().map_err(|_| NvmlError::NotSupported)?;
    let empty = nvmlProcessInfo_t {
        pid: 0,
        usedGpuMemory: 0,
        gpuInstanceId: 0,
        computeInstanceId: 0,
    };
    // SAFETY: as in `samples`.
    let ask = |room: &mut [_], count: &mut u32| unsafe {
        function(device.handle(), count, room.as_mut_ptr())
    };
    Ok(list(empty, ask)?.into_iter().map(Into::into).collect())
}

/// Gets a list from the driver. `ask` is given room for some items, all `empty`,
/// and their number. It fills them in and sets how many there are. That number
/// is not trusted: there are never more items than there was room for.
///
/// The wrapper's own functions ask for the number first, and these lists are
/// nearly all that reading a card costs.
fn list<T: Clone>(
    empty: T,
    mut ask: impl FnMut(&mut [T], &mut u32) -> nvmlReturn_t,
) -> Answer<Vec<T>> {
    let mut room = ROOM;
    for _ in 0..TRIES {
        let mut items = vec![empty.clone(); room as usize];
        let mut count = room;
        let code = ask(&mut items, &mut count);
        if code == nvmlReturn_enum_NVML_SUCCESS {
            items.truncate(count as usize);
            return Ok(items);
        }
        match NvmlError::from(code) {
            // More programs can start before the next try.
            NvmlError::InsufficientSize(_) => {
                room = count.max(room).saturating_add(ROOM).min(MOST_ROOM);
            }
            error => return Err(error),
        }
    }
    Err(NvmlError::InsufficientSize(None))
}

/// The load of each program since the last reading, from the samples that `ask`
/// gets from the driver. It is given the time that they must be newer than.
fn program_loads(
    counted: &mut Option<Counted>,
    now: Instant,
    clock: impl Fn() -> u64,
    ask: impl FnOnce(Option<u64>) -> Answer<Vec<ProcessUtilizationSample>>,
) -> HashMap<u32, f32> {
    let since = since(*counted, now, clock());
    let samples = match ask(since) {
        Ok(samples) => samples,
        // This is how the driver says that there are no samples.
        Err(NvmlError::NotFound) => Vec::new(),
        // The next reading covers this time too.
        Err(_) => return HashMap::new(),
    };
    // The driver may have taken a sample while it was asked.
    let (loads, newest) = loads(&samples, since, clock());
    *counted = Some(Counted { at: now, newest });
    loads
}

/// Microseconds since 1970, the clock that samples are marked with.
fn clock() -> u64 {
    let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH);
    since_1970.map_or(0, |time| time.as_micros() as u64)
}

/// The card these answers describe. `None` if it does not answer any more.
fn card(answers: Answers, loads: &HashMap<u32, f32>) -> Option<GpuCard> {
    let load = figure(answers.load)?;
    let memory = figure(answers.memory)?;
    let temperature_c = figure(answers.temperature)?;
    let milliwatts = figure(answers.milliwatts)?;
    if load.is_none() && memory.is_none() && temperature_c.is_none() && milliwatts.is_none() {
        return None;
    }
    let (memory_used, memory_total) = memory.map_or((0, 0), |memory| (memory.used, memory.total));

    // A program that both draws and computes is in both lists, with the same
    // memory. The map also sorts them.
    let mut programs: BTreeMap<u32, u64> = BTreeMap::new();
    for list in [answers.graphics, answers.compute] {
        for process in figure(list)?.unwrap_or_default() {
            let memory = match process.used_gpu_memory {
                // More than the card has is no real figure.
                UsedGpuMemory::Used(memory) if memory <= memory_total || memory_total == 0 => {
                    memory
                }
                _ => 0,
            };
            let known = programs.entry(process.pid).or_default();
            *known = memory.max(*known);
        }
    }
    let program = |(pid, memory)| GpuProgram {
        pid: pid as i32,
        load: loads.get(&pid).copied().unwrap_or(0.0),
        memory,
    };
    Some(GpuCard {
        name: figure(answers.name)?.unwrap_or_else(|| "NVIDIA graphics card".to_string()),
        load: load.map_or(0.0, |load| share(load.gpu)),
        memory_used,
        memory_total,
        temperature_c,
        watts: milliwatts.map(|milliwatts| milliwatts as f32 / 1000.0),
        programs: programs.into_iter().map(program).collect(),
    })
}

/// The answer, or `Some(None)` if this card has none to give. `None` if the
/// error says that the whole card is gone.
fn figure<T>(answer: Answer<T>) -> Option<Option<T>> {
    match answer {
        Ok(value) => Some(Some(value)),
        Err(
            NvmlError::GpuLost
            | NvmlError::ResetRequired
            | NvmlError::Uninitialized
            | NvmlError::DriverNotLoaded
            | NvmlError::LibRmVersionMismatch,
        ) => None,
        Err(_) => Some(None),
    }
}

/// The newest sample that was counted before. `None` if the next ones are only
/// a baseline: in the first reading, after a long pause, or if the clock was
/// set back, because the driver would then hold back all samples for a while.
fn since(counted: Option<Counted>, now: Instant, clock: u64) -> Option<u64> {
    counted
        .filter(|counted| now.saturating_duration_since(counted.at) <= LONGEST_GAP)
        .map(|counted| counted.newest)
        .filter(|&newest| newest <= clock)
}

/// The load of each program in the samples after `since`, and the newest
/// sample. The driver keeps old samples, and gives them too if `since` is
/// `None`, so those are not counted.
fn loads(
    samples: &[ProcessUtilizationSample],
    since: Option<u64>,
    clock: u64,
) -> (HashMap<u32, f32>, u64) {
    // Drivers are known to give impossible values now and then. A time to come
    // would also keep all real samples out.
    let possible =
        |sample: &&ProcessUtilizationSample| sample.sm_util <= 100 && sample.timestamp <= clock;
    let samples = samples.iter().filter(possible);
    let times = samples.clone().map(|sample| sample.timestamp);
    let newest = times.chain(since).max().unwrap_or(0);
    let Some(since) = since else {
        return (HashMap::new(), newest);
    };
    // The sum and the number of a program's samples.
    let mut sums: HashMap<u32, (f32, f32)> = HashMap::new();
    for sample in samples.filter(|sample| sample.timestamp > since) {
        let (sum, count) = sums.entry(sample.pid).or_default();
        *sum += share(sample.sm_util);
        *count += 1.0;
    }
    let mean = |(pid, (sum, count))| (pid, sum / count);
    (sums.into_iter().map(mean).collect(), newest)
}

/// A percentage as a share from 0 to 1.
fn share(percent: u32) -> f32 {
    percent.min(100) as f32 / 100.0
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use nvml_wrapper_sys::bindings::{
        nvmlReturn_enum_NVML_ERROR_INSUFFICIENT_SIZE, nvmlReturn_enum_NVML_ERROR_NOT_FOUND,
    };

    use super::*;

    const MB: u64 = 1_000_000;
    /// The time of the readings below, in microseconds since 1970.
    const CLOCK: u64 = 1000;

    fn process(pid: u32, used_gpu_memory: UsedGpuMemory) -> ProcessInfo {
        ProcessInfo {
            pid,
            used_gpu_memory,
            gpu_instance_id: None,
            compute_instance_id: None,
        }
    }

    fn sample(pid: u32, timestamp: u64, sm_util: u32) -> ProcessUtilizationSample {
        ProcessUtilizationSample {
            pid,
            timestamp,
            sm_util,
            mem_util: 90,
            enc_util: 90,
            dec_util: 90,
        }
    }

    /// A card that answers everything.
    fn answers() -> Answers {
        Answers {
            name: Ok("Made-up card".to_string()),
            load: Ok(Utilization { gpu: 52, memory: 9 }),
            memory: Ok(MemoryInfo {
                free: 5000 * MB,
                reserved: 1000 * MB,
                total: 8000 * MB,
                used: 2000 * MB,
                version: 2,
            }),
            temperature: Ok(44),
            milliwatts: Ok(14_500),
            graphics: Ok(vec![process(10, UsedGpuMemory::Used(300 * MB))]),
            compute: Ok(Vec::new()),
        }
    }

    fn read(answers: Answers) -> GpuCard {
        card(answers, &HashMap::from([(10, 0.4)])).unwrap()
    }

    /// A driver with a list of this many numbers, and how often it was asked.
    fn listed(length: u32) -> (Answer<Vec<u32>>, u32) {
        let mut asked = 0;
        let answer = list(0, |room: &mut [u32], count| {
            asked += 1;
            *count = length;
            if room.len() < length as usize {
                return nvmlReturn_enum_NVML_ERROR_INSUFFICIENT_SIZE;
            }
            for (number, item) in (0..length).zip(room) {
                *item = number;
            }
            nvmlReturn_enum_NVML_SUCCESS
        });
        (answer, asked)
    }

    #[test]
    fn a_list_is_asked_for_once_unless_it_is_long() {
        for (length, times) in [(0, 1), (20, 1), (ROOM, 1), (ROOM + 1, 2), (5000, 2)] {
            let (answer, asked) = listed(length);
            assert_eq!(answer.unwrap(), (0..length).collect::<Vec<_>>());
            assert_eq!(asked, times, "{length}");
        }
    }

    #[test]
    fn a_wrong_count_gives_no_more_than_the_room_and_nothing_undefined() {
        for (claimed, length) in [(5, 5), (ROOM + 7, ROOM), (u32::MAX, ROOM)] {
            // It fills in only two items.
            let answer = list(0, |room: &mut [u32], count| {
                room[..2].fill(9);
                *count = claimed;
                nvmlReturn_enum_NVML_SUCCESS
            });
            let mut expected = vec![0; length as usize];
            expected[..2].fill(9);
            assert_eq!(answer.unwrap(), expected, "{claimed}");
        }
    }

    #[test]
    fn a_list_that_keeps_growing_or_fails_is_an_error() {
        let growing = list(0, |_: &mut [u32], count| {
            *count += 1000;
            nvmlReturn_enum_NVML_ERROR_INSUFFICIENT_SIZE
        });
        assert!(matches!(growing, Err(NvmlError::InsufficientSize(_))));
        let mut asked = 0;
        let failed = list(0, |_: &mut [u32], _| {
            asked += 1;
            nvmlReturn_enum_NVML_ERROR_NOT_FOUND
        });
        assert!(matches!(failed, Err(NvmlError::NotFound)));
        assert_eq!(asked, 1);
    }

    #[test]
    fn a_card_is_read() {
        assert_eq!(
            read(answers()),
            GpuCard {
                name: "Made-up card".to_string(),
                load: 0.52,
                memory_used: 2000 * MB,
                memory_total: 8000 * MB,
                temperature_c: Some(44),
                watts: Some(14.5),
                programs: vec![GpuProgram {
                    pid: 10,
                    load: 0.4,
                    memory: 300 * MB,
                }],
            }
        );
    }

    #[test]
    fn unsupported_figures_are_missing() {
        let card = read(Answers {
            temperature: Err(NvmlError::NotSupported),
            milliwatts: Err(NvmlError::NotSupported),
            graphics: Err(NvmlError::NotSupported),
            ..answers()
        });
        assert_eq!((card.temperature_c, card.watts), (None, None));
        assert!(card.programs.is_empty());
        assert_eq!(card.load, 0.52);
        let card = read(Answers {
            load: Err(NvmlError::NotSupported),
            memory: Err(NvmlError::Unknown),
            ..answers()
        });
        assert_eq!(
            (card.load, card.memory_used, card.memory_total),
            (0.0, 0, 0)
        );
        assert_eq!(card.temperature_c, Some(44));
        // Without a total there is nothing to compare a program's memory with.
        assert_eq!(card.programs[0].memory, 300 * MB);
    }

    #[test]
    fn a_card_that_stops_answering_is_left_out() {
        let lost = Answers {
            load: Err(NvmlError::GpuLost),
            ..answers()
        };
        assert_eq!(card(lost, &HashMap::new()), None);
        let silent = Answers {
            load: Err(NvmlError::Unknown),
            memory: Err(NvmlError::Unknown),
            temperature: Err(NvmlError::Unknown),
            milliwatts: Err(NvmlError::NotSupported),
            ..answers()
        };
        assert_eq!(card(silent, &HashMap::new()), None);
    }

    #[test]
    fn a_program_that_draws_and_computes_counts_once() {
        let card = read(Answers {
            graphics: Ok(vec![
                process(20, UsedGpuMemory::Used(50 * MB)),
                process(10, UsedGpuMemory::Used(300 * MB)),
            ]),
            compute: Ok(vec![
                process(30, UsedGpuMemory::Used(70 * MB)),
                process(10, UsedGpuMemory::Used(300 * MB)),
                process(20, UsedGpuMemory::Unavailable),
            ]),
            ..answers()
        });
        let programs: Vec<_> = card.programs.iter().map(|p| (p.pid, p.memory)).collect();
        assert_eq!(programs, [(10, 300 * MB), (20, 50 * MB), (30, 70 * MB)]);
        assert_eq!(card.programs[0].load, 0.4);
        assert_eq!(card.programs[1].load, 0.0);
    }

    #[test]
    fn memory_the_driver_cannot_tell_is_zero() {
        for unknown in [
            UsedGpuMemory::Unavailable,
            UsedGpuMemory::Used(u64::MAX - 1),
        ] {
            let card = read(Answers {
                graphics: Ok(vec![process(10, unknown)]),
                ..answers()
            });
            assert_eq!(card.programs[0].memory, 0);
        }
    }

    #[test]
    fn the_first_reading_only_sets_the_baseline() {
        // The driver still has samples of what ran long ago.
        let old = [sample(10, 500, 80), sample(20, 900, 30)];
        assert_eq!(loads(&old, None, CLOCK), (HashMap::new(), 900));
        assert_eq!(loads(&[], None, CLOCK), (HashMap::new(), 0));
    }

    #[test]
    fn only_samples_since_the_last_reading_count() {
        let samples = [sample(10, 900, 80), sample(20, 901, 30), sample(30, 950, 0)];
        let (loads, newest) = loads(&samples, Some(900), CLOCK);
        assert_eq!(loads, HashMap::from([(20, 0.3), (30, 0.0)]));
        assert_eq!(newest, 950);
    }

    #[test]
    fn no_new_samples_keep_the_baseline() {
        assert_eq!(loads(&[], Some(900), CLOCK), (HashMap::new(), 900));
        assert_eq!(loads(&[sample(10, 700, 80)], Some(900), CLOCK).1, 900);
    }

    #[test]
    fn several_samples_of_a_program_are_averaged() {
        let samples = [sample(10, 901, 20), sample(10, 902, 60)];
        assert_eq!(loads(&samples, Some(900), CLOCK).0[&10], 0.4);
    }

    #[test]
    fn impossible_samples_are_ignored() {
        let samples = [sample(10, 901, u32::MAX), sample(20, 901, 101)];
        assert_eq!(loads(&samples, Some(900), CLOCK).0, HashMap::new());
        assert_eq!(loads(&[sample(10, 901, 100)], Some(900), CLOCK).0[&10], 1.0);
        // From the future, or worthless, so neither moves the baseline.
        let samples = [sample(10, CLOCK + 1, 50), sample(20, 950, 101)];
        assert_eq!(loads(&samples, Some(900), CLOCK), (HashMap::new(), 900));
        assert_eq!(loads(&samples, None, CLOCK), (HashMap::new(), 0));
    }

    #[test]
    fn a_long_pause_or_a_clock_set_back_starts_again() {
        let at = Instant::now();
        let counted = Some(Counted { at, newest: 5000 });
        let later = |seconds| at + Duration::from_secs(seconds);
        assert_eq!(since(counted, later(1), 5001), Some(5000));
        assert_eq!(since(counted, later(15), 5001), Some(5000));
        assert_eq!(since(counted, later(16), 5001), None);
        assert_eq!(since(counted, later(1), 4999), None);
        assert_eq!(since(None, at, 5001), None);
    }

    #[test]
    fn samples_taken_while_asking_count() {
        let clock = Cell::new(1000);
        let mut counted = Some(Counted {
            at: Instant::now(),
            newest: 900,
        });
        let loads = program_loads(
            &mut counted,
            Instant::now(),
            || clock.get(),
            |since| {
                assert_eq!(since, Some(900));
                clock.set(1010);
                Ok(vec![sample(10, 1005, 40)])
            },
        );
        assert_eq!(loads, HashMap::from([(10, 0.4)]));
        assert_eq!(counted.unwrap().newest, 1005);
    }

    #[test]
    fn no_samples_are_a_baseline_and_a_failure_is_not() {
        let mut counted = None;
        let mut read = |answer| program_loads(&mut counted, Instant::now(), || CLOCK, |_| answer);
        read(Err(NvmlError::NotFound));
        // The first sample ever is newer than nothing.
        assert_eq!(read(Ok(vec![sample(10, 800, 40)]))[&10], 0.4);
        assert!(read(Err(NvmlError::Unknown)).is_empty());
        assert_eq!(counted.unwrap().newest, 800);
    }

    #[test]
    fn no_driver_is_fine() {
        assert!(Nvidia::open("libsyslounge-no-such-library.so.1").is_none());
    }

    #[test]
    fn whatever_this_pc_has_gives_sane_values() {
        // Without a card or driver there is nothing to read, which is fine too.
        let Some(mut source) = nvidia() else { return };
        for _ in 0..2 {
            for card in source.read() {
                assert!(!card.name.is_empty());
                assert!((0.0..=1.0).contains(&card.load));
                assert!(card.memory_used <= card.memory_total);
                assert!(card.programs.is_sorted_by(|a, b| a.pid < b.pid));
                for program in card.programs {
                    assert!((0.0..=1.0).contains(&program.load));
                    assert!(card.memory_total == 0 || program.memory <= card.memory_total);
                }
            }
        }
    }
}
