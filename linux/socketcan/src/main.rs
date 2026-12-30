//! Full NMEA 2000 node on Linux SocketCAN.
//!
//! Same shape as the boards: one identity from `shared-core`, the same PGN
//! generators, the same publishing loop. Only the driver and the runtime differ.
//!
//! ```bash
//! cargo run -- can0 3
//! ```

use std::sync::Arc;

use anyhow::{Context, Result};
use korri_n2k::protocol::management::address_manager::AddressManager;
use korri_n2k::protocol::management::address_supervisor::AddressService;
use korri_n2k::protocol::transport::fast_packet::FAST_PACKET_PGNS_ALL;
use korri_n2k::protocol::transport::fast_packet::assembler::{FastPacketAssembler, ProcessResult};
use korri_n2k::protocol::transport::traits::korri_timer::{Clock, TokioTimer};
use shared_core::publisher::publish;
use shared_core::samples::{Depth, Position, Speed};
use socketcan_node::{SocketCanBus, identity, iso_name};

#[tokio::main]
async fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let interface = arguments.next().unwrap_or_else(|| "can0".to_string());
    let identity_number = arguments.next().unwrap_or_else(|| "3".to_string());
    let identity = identity(&identity_number)?;

    println!("opening {interface} with shared-core IDENTITY_{identity_number}");

    let bus = SocketCanBus::open(&interface)?;
    let name = iso_name(identity);
    println!(
        "ISO NAME: 0x{:016X}, strategy {:?}",
        name.raw(),
        identity.strategy
    );

    // Synchronous. It only fails when the NAME contradicts the strategy, and the
    // identity derives the AAC bit from that strategy, so it cannot.
    let manager = AddressManager::new(bus, TokioTimer::new(), name, identity.strategy)
        .map_err(|fault| anyhow::anyhow!("{fault}"))
        .context("the NAME must match its address claim strategy")?;

    // 4 queued commands, 64 buffered incoming frames. A full frame channel drops
    // rather than queues: address management is never delayed by a slow reader.
    let parts = AddressService::new(manager, 4, 64).into_parts();
    let handle = parts.handle.expect("a command channel was requested");
    let mut frames = parts.frames.expect("a frame channel was requested");

    // The claim starts here. `drive` returns only on a bus error, and that error
    // is terminal: the node keeps no address afterwards.
    tokio::spawn(async move {
        if let Err(error) = parts.runner.drive().await {
            eprintln!("address management stopped: {error:?}");
        }
    });

    // The same generators the boards publish, one task each.
    let handle = Arc::new(handle);
    tokio::spawn(publish(handle.clone(), Position::new()));
    tokio::spawn(publish(handle.clone(), Depth::new()));
    tokio::spawn(publish(handle, Speed::new()));

    // Every Fast Packet PGN canboat declares, not only those in the manifest.
    // A listener forwards what it cannot decode, so it wants the full table.
    let mut assembler = FastPacketAssembler::with_pgns(FAST_PACKET_PGNS_ALL);
    let clock = TokioTimer::new();

    // `None` means the runner stopped and dropped the channel.
    while let Some(frame) = frames.recv().await {
        let pgn = frame.id.pgn();
        let source = frame.id.source_address();

        // Branch on `handles`, never on the decode result: the first fragment of
        // a Fast Packet decodes fine and returns wrong values.
        if !assembler.handles(pgn) {
            println!(
                "PGN {pgn:>6} from {source:>3}: {:02X?}",
                &frame.data[..frame.len]
            );
            continue;
        }

        let now_ms = clock.now_ms();
        if let ProcessResult::MessageComplete(message) =
            assembler.process_frame(now_ms, pgn, source, &frame.data)
        {
            println!(
                "PGN {pgn:>6} from {source:>3}: {} bytes {:02X?}",
                message.len,
                &message.payload[..message.len]
            );
        }
    }

    println!("runner gone, nothing left to read");
    Ok(())
}
