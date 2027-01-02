//! Finding a 3D mouse on Linux. The kernel exposes every HID interface as `/dev/hidrawN`, with
//! its report descriptor and ids under `/sys/class/hidraw/hidrawN/device/`. Reading them is plain
//! file I/O, so no udev or hidapi library is needed.

use std::cell::RefCell;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use solidcraft_space_mouse::{Descriptor, Layout};

use super::{CalibrationOf, Candidate, Followed, Following, ReportSource};

const SYSFS: &str = "/sys/class/hidraw";
const DEV: &str = "/dev";

/// `O_NONBLOCK` on Linux's common architectures (x86, ARM, RISC-V). The device is opened with it so
/// a read with nothing to read returns at once and the reader can see whether it should stop.
pub const O_NONBLOCK: i32 = 0o4000;

/// Opens a hidraw node the way the Direct reader reads it: read-only and non-blocking.
pub fn open(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(path)
}

/// How long the reader waits when the device has nothing to say, which is also the most a report
/// can be delayed.
const IDLE_POLL: Duration = Duration::from_millis(5);

pub struct Device {
    pub path: PathBuf,
    pub layout: Layout,
    /// Its vendor and product ids, when the kernel gives them.
    pub ids: Option<(u16, u16)>,
}

/// Every hidraw interface that is a multi-axis controller with motion axes, whoever made it, in
/// node order. All of them: the first may be a Universal Receiver with nothing paired, which opens
/// and never sends a thing, or one the user may not open.
pub fn find() -> Vec<Device> {
    find_in(Path::new(SYSFS), Path::new(DEV))
}

fn find_in(sysfs: &Path, dev: &Path) -> Vec<Device> {
    let Ok(entries) = std::fs::read_dir(sysfs) else { return Vec::new() };
    let mut names: Vec<_> = entries.filter_map(Result::ok).map(|entry| entry.file_name()).collect();
    // By node number, so hidraw2 comes before hidraw12.
    names.sort_by_cached_key(|name| (name.to_str().and_then(|name| name.strip_prefix("hidraw")?.parse::<u32>().ok()), name.clone()));
    names.into_iter().filter_map(|name| probe(&sysfs.join(&name), dev.join(&name))).collect()
}

/// An open hidraw node. It is non-blocking, so a read never waits, whatever timeout it is given.
pub struct Node {
    path: PathBuf,
    file: RefCell<Box<dyn Read>>,
}

impl Node {
    pub fn new(path: PathBuf, file: Box<dyn Read>) -> Self {
        Self { path, file: RefCell::new(file) }
    }
}

impl ReportSource for Node {
    fn read_report(&self, report: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
        let mut file = self.file.try_borrow_mut().map_err(|error| error.to_string())?;
        match file.read(report) {
            Ok(0) => Err("end of file".to_string()),
            Ok(size) => Ok(size),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(0),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Reads every node in `open` and follows the one in use ([`Following`]), until all are gone (end of
/// file or an error) or `look` returns None. `look` is asked whenever no node has anything, with a
/// test of whether a path is being read, and returns the nodes to read as well; the reader then
/// waits [`IDLE_POLL`]. `calibration` says where each device rests.
pub(super) fn follow_reports(
    open: Vec<Candidate<Node>>,
    calibration: CalibrationOf<'_>,
    mut emit: impl FnMut(Followed<'_>),
    mut look: impl FnMut(&dyn Fn(&Path) -> bool) -> Option<Vec<Candidate<Node>>>,
) {
    let mut following = Following::new();
    for node in open {
        following.add(node, &mut emit);
    }
    let mut report = [0_u8; super::REPORT_BUFFER_BYTES];
    while !following.candidates.is_empty() {
        if following.pass(&mut report, &Instant::now, calibration, &mut emit) || following.candidates.is_empty() {
            continue;
        }
        let Some(new) = look(&|path| following.candidates.iter().any(|node| node.device.path == path)) else { return };
        for node in new {
            following.add(node, &mut emit);
        }
        std::thread::sleep(IDLE_POLL);
    }
}

fn probe(sysfs: &Path, path: PathBuf) -> Option<Device> {
    let descriptor = Descriptor::parse(&std::fs::read(sysfs.join("device/report_descriptor")).ok()?);
    // A controller that declares no motion axis (buttons only, say) isn't read.
    let layout = descriptor.is_multi_axis_controller().then(|| descriptor.layout()).flatten()?;
    let ids = std::fs::read_to_string(sysfs.join("device/uevent")).ok().as_deref().and_then(ids);
    Some(Device { path, layout, ids })
}

/// The vendor and product ids in a HID device's uevent: `HID_ID=bus:vendor:product`, in hex.
fn ids(uevent: &str) -> Option<(u16, u16)> {
    let id = uevent.lines().find_map(|line| line.strip_prefix("HID_ID="))?;
    let mut hex = id.split(':').skip(1).map(|part| u32::from_str_radix(part, 16).ok().and_then(|v| u16::try_from(v).ok()));
    Some((hex.next()??, hex.next()??))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real EACCES, as a user without the udev rule gets: a file of the user's own with no permission
    /// bits. Skipped for root, which can open anything.
    #[test]
    fn a_device_without_permission_is_denied_and_the_daemon_takes_over_within_the_backoff() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if std::fs::metadata("/proc/self").is_ok_and(|meta| meta.uid() == 0) {
            return;
        }
        let dir = std::env::temp_dir().join(format!("sc-hidraw-denied-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let node = dir.join("hidraw0");
        std::fs::write(&node, [0_u8; 4]).unwrap();
        std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o000)).unwrap();
        let denied = open(&node);
        std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(open(&node).is_ok(), "the same node opens once it is readable");
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(denied.err().map(|error| error.kind()), Some(std::io::ErrorKind::PermissionDenied));
        // The failure is the choice's `since_failed`, with an injected clock: inside the backoff the
        // daemon is read, whichever driver was asked for; after it the device is tried again.
        use super::super::{Pick, SpaceMouseDriver, UNREADABLE_RETRY, choose, direct_usable};
        for wanted in [SpaceMouseDriver::Automatic, SpaceMouseDriver::Spacenavd, SpaceMouseDriver::Direct] {
            for ago in [Duration::ZERO, Duration::from_secs(29)] {
                assert_eq!(choose(wanted, true, direct_usable(true, Some(ago), UNREADABLE_RETRY)), Some(Pick::Spacenavd), "{wanted:?} {ago:?}");
            }
        }
        assert_eq!(choose(SpaceMouseDriver::Direct, true, direct_usable(true, Some(UNREADABLE_RETRY), UNREADABLE_RETRY)), Some(Pick::Direct));
        // And the daemon's own reader delivers over a fake connection.
        let (mut daemon, client) = std::os::unix::net::UnixStream::pair().unwrap();
        let mut record = [0_u8; 32];
        record[4..8].copy_from_slice(&100_i32.to_ne_bytes());
        std::io::Write::write_all(&mut daemon, &record).unwrap();
        drop(daemon);
        let mut seen = 0;
        super::super::spacenavd::read(client, |_| seen += 1, |_, _| {}, || false, Duration::from_secs(3600));
        assert_eq!(seen, 1);
    }

    /// Reads one scripted node, giving what was published and how often the reader looked around;
    /// `stop` is what it is told.
    fn read_script(script: crate::space_mouse::fake::Script, stop: bool) -> (Vec<Vec<u8>>, u32) {
        let node = Candidate { device: Node::new("hidraw0".into(), Box::new(script)), layout: Layout::default(), ids: None, strings: Vec::new() };
        let (mut seen, mut asked) = (Vec::new(), 0);
        follow_reports(
            vec![node],
            &|_| None,
            |event| {
                if let Followed::Report(_, report) = event {
                    seen.push(report.to_vec());
                }
            },
            |is_read| {
                assert!(is_read(Path::new("hidraw0")) && !is_read(Path::new("hidraw1")));
                asked += 1;
                (!stop).then(Vec::new)
            },
        );
        (seen, asked)
    }

    #[test]
    fn reports_come_through_idle_gaps_until_the_device_ends_or_a_stop() {
        use crate::space_mouse::fake::Script;
        let mut script = Script::new();
        script.timeout(ErrorKind::WouldBlock).data(&[1, 2, 3]).timeout(ErrorKind::WouldBlock).data(&[4]).end();
        assert_eq!(read_script(script, false), (vec![vec![1, 2, 3], vec![4]], 2));
        let mut script = Script::new();
        script.data(&[1]).timeout(ErrorKind::WouldBlock).data(&[2]);
        assert_eq!(read_script(script, true).0, [vec![1]], "a stop at an idle moment ends the read");
        // An unplugged device is an error, which ends the read as before.
        let mut script = Script::new();
        script.data(&[1]).fail(ErrorKind::BrokenPipe).data(&[2]);
        assert_eq!(read_script(script, false).0, [vec![1]]);
    }

    /// Every 3D mouse is found, in node order, not only the first: an idle Universal Receiver before
    /// the SpaceMouse kept it from being read.
    #[test]
    fn every_3d_mouse_is_found_in_node_order() {
        // Generic Desktop, Multi-Axis Controller: report 1 with X, Y and Z as 16-bit values.
        const MOUSE: &[u8] = &[
            0x05, 0x01, 0x09, 0x08, 0xa1, 0x01, 0x85, 0x01, 0x16, 0xa2, 0xfe, 0x26, 0x5e, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x32, 0x75, 0x10, 0x95,
            0x03, 0x81, 0x02, 0xc0,
        ];
        // Generic Desktop, Keyboard.
        const KEYBOARD: &[u8] = &[0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0xc0];
        let dir = std::env::temp_dir().join(format!("sc-hidraw-find-{}", std::process::id()));
        for (name, descriptor, product) in [("hidraw12", MOUSE, "C63A"), ("hidraw2", MOUSE, "C652"), ("hidraw1", KEYBOARD, "C31C")] {
            let device = dir.join(name).join("device");
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("report_descriptor"), descriptor).unwrap();
            std::fs::write(device.join("uevent"), format!("HID_ID=0003:0000256F:0000{product}\n")).unwrap();
        }
        let found = find_in(&dir, Path::new("/dev"));
        std::fs::remove_dir_all(&dir).ok();
        let found: Vec<_> = found.iter().map(|device| (device.path.clone(), device.ids)).collect();
        assert_eq!(found, [(PathBuf::from("/dev/hidraw2"), Some((0x256f, 0xc652))), (PathBuf::from("/dev/hidraw12"), Some((0x256f, 0xc63a)))]);
    }

    #[test]
    fn ids_come_from_the_uevent() {
        let wireless = "DRIVER=hid-generic\nHID_ID=0005:0000256F:0000C63A\nHID_NAME=SpaceMouse Wireless BT\n";
        assert_eq!(ids(wireless), Some((0x256f, 0xc63a)));
        assert_eq!(ids("HID_ID=0003:0000046D\n"), None);
        assert_eq!(ids("HID_ID=0003:0001046D:0000C62B\n"), None, "a vendor past 16 bits isn't a USB id");
        assert_eq!(ids("HID_NAME=keyboard\n"), None);
    }
}
