//! What every Linux binary shares: the SocketCAN driver and the identity helpers.

use std::time::Duration;

use anyhow::{Context, Result};
use korri_n2k::protocol::management::iso_name::IsoName;
use korri_n2k::protocol::transport::can_frame::CanFrame;
use korri_n2k::protocol::transport::can_id::CanId;
use korri_n2k::protocol::transport::traits::can_bus::CanBus;
use shared_core::instances::{IsoIdentity, by_name};
use socketcan::tokio::CanSocket;
use socketcan::{CanDataFrame, EmbeddedFrame, ExtendedId, Id, SocketOptions};

/// SocketCAN driver.
///
/// Two rules the `CanBus` contract asks for, and how they are met here.
///
/// `recv` is cancelled often, so it must be safe to drop. It is: the frame
/// stays in the kernel socket buffer until the read actually succeeds.
///
/// Any `Err` stops the runner for good, so transient conditions are absorbed
/// rather than returned. A full transmit queue is retried, not reported.
pub struct SocketCanBus {
    socket: CanSocket,
    error_frames: u32,
}

impl SocketCanBus {
    pub fn open(interface: &str) -> Result<Self> {
        let socket =
            CanSocket::open(interface).with_context(|| format!("cannot open {interface}"))?;
        Ok(Self {
            socket,
            error_frames: 0,
        })
    }

    /// Ask the kernel for error frames too. `recv` counts and skips them.
    pub fn accept_error_frames(&self) -> Result<()> {
        self.socket
            .set_error_filter_accept_all()
            .context("cannot enable CAN error frames")
    }

    /// Error frames seen since `open`. Always 0 without `accept_error_frames`.
    pub fn error_frames(&self) -> u32 {
        self.error_frames
    }
}

impl CanBus for SocketCanBus {
    type Error = std::io::Error;

    async fn send(&mut self, frame: &CanFrame) -> Result<(), Self::Error> {
        let id = ExtendedId::new(frame.id.0).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a 29-bit identifier")
        })?;
        let data = CanDataFrame::new(id, &frame.data[..frame.len]).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "payload over 8 bytes")
        })?;

        loop {
            match self.socket.write_frame(data.into()).await {
                Ok(()) => return Ok(()),
                // The transmit queue is full: back off instead of killing the
                // runner. Only a broken socket is worth reporting.
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                Err(err) => return Err(err),
            }
        }
    }

    async fn recv(&mut self) -> Result<CanFrame, Self::Error> {
        loop {
            let frame = self.socket.read_frame().await?;

            if matches!(frame, socketcan::CanFrame::Error(_)) {
                self.error_frames = self.error_frames.saturating_add(1);
                continue;
            }

            // Standard identifiers are not NMEA 2000.
            let Id::Extended(id) = frame.id() else {
                continue;
            };

            let payload = frame.data();
            let mut data = [0u8; 8];
            data[..payload.len()].copy_from_slice(payload);

            return Ok(CanFrame {
                id: CanId(id.as_raw()),
                data,
                len: payload.len(),
            });
        }
    }
}

/// Build the NAME from the shared identity, exactly as `app.rs` does on a board.
pub fn iso_name(identity: &IsoIdentity) -> IsoName {
    IsoName::builder()
        .unique_number(identity.unique_number)
        .manufacturer_code(identity.manufacturer_code)
        .device_function(identity.device_function)
        .device_class(identity.device_class)
        .device_instance(identity.device_instance)
        .system_instance(identity.system_instance)
        .industry_group(identity.industry_group)
        .arbitrary_address_capable(identity.is_arbitrary_address_capable())
        .build()
}

/// Parse an identity argument: `1` to `5`, `fixed`, or `list`.
pub fn identity(name: &str) -> Result<&'static IsoIdentity> {
    by_name(name).ok_or_else(|| {
        anyhow::anyhow!("identity must be 1, 2, 3, 4, 5, fixed, or list; received {name}")
    })
}
