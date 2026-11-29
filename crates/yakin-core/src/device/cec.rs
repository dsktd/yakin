//! The TV over HDMI CEC, through the kernel's CEC API (`/dev/cecN`). One thread owns the
//! adapter: it runs the power owner's TV [`Command`]s and reports what the bus says as
//! [`Fact`]s, the TV's own broadcasts included. Six opcodes and one logical address, Playback;
//! the remote's keys stay with the kernel. The translation both ways is pure, the thread thin.

use std::path::Path;
use std::time::Duration;

use cec_linux::CecDevice;
use cec_linux::CecEvent;
use cec_linux::CecLogAddrType;
use cec_linux::CecLogAddrs;
use cec_linux::CecLogicalAddress;
use cec_linux::CecModeFollower;
use cec_linux::CecModeInitiator;
use cec_linux::CecOpcode;
use cec_linux::CecPhysicalAddress;
use cec_linux::CecPrimDevType;
use cec_linux::PollFlags;
use cec_linux::PollTimeout;
use cec_linux::VendorID;
use cec_linux::Version;
use crossbeam_channel::Receiver;
use crossbeam_channel::TryRecvError;
use log::info;
use log::warn;

use crate::Result;
use crate::power::Command;
use crate::power::Fact;
use crate::power::Link;
use crate::power::Outcome;
use crate::power::Source;
use crate::power::TvPower;

const TV: u8 = 0;
const BROADCAST: u8 = 0xf;
/// How long the thread waits on the bus before it looks for a command again.
const POLL: Duration = Duration::from_millis(100);

/// One frame to put on the bus: destination, opcode, operands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub to: u8,
    pub opcode: u8,
    pub operands: Vec<u8>,
}
impl Frame {
    fn new(
        to: u8,
        opcode: CecOpcode,
        operands: &[u8],
    ) -> Self {
        Self {
            to,
            opcode: opcode.into(),
            operands: operands.to_vec(),
        }
    }
}

/// The frames that carry `command`, sent from physical address `phys`. Active Source names an
/// address, so it is left out while there is none; a command the bus has no word for is empty.
pub fn frames(
    command: Command,
    phys: Option<[u8; 2]>,
) -> Vec<Frame> {
    let active = phys.map(|phys| Frame::new(BROADCAST, CecOpcode::ActiveSource, &phys));
    match command {
        Command::TvQuery => vec![Frame::new(TV, CecOpcode::GiveDevicePowerStatus, &[])],
        Command::TvWake => std::iter::once(Frame::new(TV, CecOpcode::ImageViewOn, &[]))
            .chain(active)
            .collect(),
        Command::TvActiveSource => active.into_iter().collect(),
        Command::TvStandby => vec![Frame::new(TV, CecOpcode::Standby, &[])],
        Command::CecClaim | Command::ControllersOff | Command::Say(_) => Vec::new(),
    }
}

/// What a message heard on the bus tells of the TV: only the TV's own word counts.
pub fn fact(
    initiator: u8,
    opcode: u8,
    operands: &[u8],
) -> Option<Fact> {
    if initiator != TV {
        return None;
    }
    let power = match CecOpcode::try_from(opcode).ok()? {
        CecOpcode::ReportPowerStatus => match operands.first()? {
            // On, or on its way there
            0 | 2 => Fact::TvPower(TvPower::On, Source::Report),
            1 | 3 => Fact::TvPower(TvPower::Standby, Source::Report),
            _ => return None,
        },
        CecOpcode::Standby => Fact::TvPower(TvPower::Standby, Source::Broadcast),
        // A TV that switches inputs is on
        CecOpcode::ActiveSource | CecOpcode::RoutingChange | CecOpcode::SetStreamPath => {
            Fact::TvPower(TvPower::On, Source::Broadcast)
        }
        _ => return None,
    };
    Some(power)
}

/// The link, from the adapter's physical address and claimed logical address mask.
pub fn link(
    phys: u16,
    mask: u16,
) -> Link {
    if phys == CecPhysicalAddress::INVALID.to_num() || mask == 0 {
        Link::Unconfigured
    } else {
        Link::Configured
    }
}

/// How a send went: unacknowledged from Unregistered may go once configured, anything else
/// failed for good.
pub fn outcome(
    sent: bool,
    registered: bool,
) -> Outcome {
    match (sent, registered) {
        (true, _) => Outcome::Done,
        (false, false) => Outcome::Unreachable,
        (false, true) => Outcome::Failed,
    }
}

/// Own the adapter at `path`: claim Playback, then run `commands` and `report` each command's
/// outcome and every fact heard, until `commands` hangs up or `report` returns false. A
/// command's guard is dropped once it is sent.
pub fn run<G>(
    path: &Path,
    commands: &Receiver<(Command, G)>,
    report: impl Fn(Fact) -> bool,
) -> Result<()> {
    let cec = CecDevice::open(path)?;
    cec.set_mode(CecModeInitiator::Send, CecModeFollower::All)?;
    claim(&cec);
    info!("CEC on {}", path.display());
    loop {
        match commands.try_recv() {
            Ok((command, _guard)) => {
                let outcome = send(&cec, command);
                if !report(Fact::Outcome(command, outcome)) {
                    return Ok(());
                }
                continue;
            }
            Err(TryRecvError::Disconnected) => return Ok(()),
            Err(TryRecvError::Empty) => {}
        }
        let timeout = PollTimeout::try_from(POLL).unwrap_or(PollTimeout::NONE);
        let ready = cec.poll(PollFlags::POLLIN | PollFlags::POLLPRI, timeout)?;
        if ready.contains(PollFlags::POLLPRI)
            && let CecEvent::StateChange(change) = cec.get_event()?
        {
            let link = link(change.phys_addr.to_num(), change.log_addr_mask.bits());
            info!("CEC link {link:?}");
            if !report(Fact::CecLink(link)) {
                return Ok(());
            }
        }
        if ready.contains(PollFlags::POLLIN) {
            let message = cec.rec_for(0)?;
            let opcode = message.opcode().and_then(|opcode| opcode.ok());
            let heard = opcode.and_then(|opcode| {
                fact(
                    message.initiator().into(),
                    opcode.into(),
                    message.parameters(),
                )
            });
            if let Some(heard) = heard
                && !report(heard)
            {
                return Ok(());
            }
        }
    }
}

/// Ask for Playback, named settop. Already asked (by `cec-ctl` or before a hot plug dropped)
/// the kernel says busy and claims on its own once it has a physical address.
fn claim(cec: &CecDevice) {
    let name = match "settop".to_string().try_into() {
        Ok(name) => name,
        Err(err) => return warn!("CEC name: {err:?}"),
    };
    let addresses = CecLogAddrs::new(
        VendorID::NONE,
        Version::V1_4,
        name,
        &[CecPrimDevType::PLAYBACK],
        &[CecLogAddrType::PLAYBACK],
    );
    match cec.set_log(addresses) {
        Ok(()) => info!("CEC claimed Playback"),
        Err(err) if err.raw_os_error() == Some(nix::libc::EBUSY) => {}
        Err(err) => warn!("CEC claim: {err}"),
    }
}

/// Put `command` on the bus from whatever address the adapter has.
fn send(
    cec: &CecDevice,
    command: Command,
) -> Outcome {
    if command == Command::CecClaim {
        claim(cec);
        return Outcome::Done;
    }
    let from = cec
        .get_log()
        .ok()
        .and_then(|log| log.addresses().first().copied())
        .unwrap_or(CecLogicalAddress::UnregisteredBroadcast);
    let registered = from != CecLogicalAddress::UnregisteredBroadcast;
    let phys = cec
        .get_phys()
        .ok()
        .filter(|phys| *phys != CecPhysicalAddress::INVALID)
        .map(|phys| phys.to_bytes());
    let mut sent = true;
    for frame in frames(command, phys) {
        let to = CecLogicalAddress::try_from(frame.to).unwrap_or(CecLogicalAddress::Tv);
        let Ok(opcode) = CecOpcode::try_from(frame.opcode) else {
            continue;
        };
        if let Err(err) = cec.transmit_data(from, to, opcode, &frame.operands) {
            warn!("CEC {command:?} {opcode:?} from {from:?}: {err}");
            sent = false;
        }
    }
    outcome(sent, registered)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_frames() {
        let phys = Some([0x10, 0x00]);
        assert_eq!(
            frames(Command::TvQuery, phys),
            vec![Frame::new(TV, CecOpcode::GiveDevicePowerStatus, &[])]
        );
        assert_eq!(
            frames(Command::TvWake, phys),
            vec![
                Frame::new(TV, CecOpcode::ImageViewOn, &[]),
                Frame::new(BROADCAST, CecOpcode::ActiveSource, &[0x10, 0x00]),
            ]
        );
        // Unconfigured the wake is Image View On alone, and there is no source to name
        assert_eq!(
            frames(Command::TvWake, None),
            vec![Frame::new(TV, CecOpcode::ImageViewOn, &[])]
        );
        assert_eq!(frames(Command::TvActiveSource, None), vec![]);
        assert_eq!(
            frames(Command::TvStandby, phys),
            vec![Frame::new(TV, CecOpcode::Standby, &[])]
        );
        assert_eq!(frames(Command::ControllersOff, phys), vec![]);
    }

    #[test]
    fn test_wire_bytes() {
        // As cec-ctl names them: 0x8f, 0x04, 0x82, 0x36
        let wake = frames(Command::TvWake, Some([0x10, 0x00]));
        assert_eq!(wake[0].opcode, 0x04);
        assert_eq!(wake[1].opcode, 0x82);
        assert_eq!(frames(Command::TvQuery, None)[0].opcode, 0x8f);
        assert_eq!(frames(Command::TvStandby, None)[0].opcode, 0x36);
    }

    #[test]
    fn test_fact_from_the_tv() {
        let report = |status| fact(TV, 0x90, &[status]);
        assert_eq!(report(0), Some(Fact::TvPower(TvPower::On, Source::Report)));
        assert_eq!(report(2), Some(Fact::TvPower(TvPower::On, Source::Report)));
        assert_eq!(
            report(1),
            Some(Fact::TvPower(TvPower::Standby, Source::Report))
        );
        assert_eq!(
            report(3),
            Some(Fact::TvPower(TvPower::Standby, Source::Report))
        );
        assert_eq!(report(9), None);
        assert_eq!(fact(TV, 0x90, &[]), None);
        assert_eq!(
            fact(TV, 0x36, &[]),
            Some(Fact::TvPower(TvPower::Standby, Source::Broadcast))
        );
        for opcode in [0x82, 0x80, 0x86] {
            assert_eq!(
                fact(TV, opcode, &[0x10, 0x00]),
                Some(Fact::TvPower(TvPower::On, Source::Broadcast))
            );
        }
        // Nobody else speaks for the TV, and other opcodes say nothing
        assert_eq!(fact(4, 0x36, &[]), None);
        assert_eq!(fact(8, 0x82, &[0x20, 0x00]), None);
        assert_eq!(fact(TV, 0x47, b"TV"), None);
    }

    #[test]
    fn test_link() {
        assert_eq!(link(0x1000, 1 << 4), Link::Configured);
        assert_eq!(link(0xffff, 0), Link::Unconfigured);
        assert_eq!(link(0x1000, 0), Link::Unconfigured);
        assert_eq!(link(0xffff, 1 << 4), Link::Unconfigured);
    }

    #[test]
    fn test_outcome() {
        assert_eq!(outcome(true, true), Outcome::Done);
        assert_eq!(outcome(true, false), Outcome::Done);
        assert_eq!(outcome(false, false), Outcome::Unreachable);
        assert_eq!(outcome(false, true), Outcome::Failed);
    }
}
