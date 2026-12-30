//! Multi-address NMEA 2000 node on Linux SocketCAN.
//!
//! Runs two Controller Applications on one SocketCAN interface with a single
//! `AddressRunner`. Both start at address 80 (`IDENTITY_3` and `IDENTITY_4` by
//! default), arbitrate locally, and see each other's traffic (including Fast
//! Packet) on the shared `AddressFrames`.
//!
//! ```bash
//! cargo run --bin multi_address -- can0 3 4
//! ```

use std::sync::Arc;

use anyhow::{Context, Result};
use korri_n2k::protocol::management::address_manager::AddressManager;
use korri_n2k::protocol::management::address_supervisor::AddressService;
use korri_n2k::protocol::transport::fast_packet::FAST_PACKET_PGNS_ALL;
use korri_n2k::protocol::transport::fast_packet::assembler::{FastPacketAssembler, ProcessResult};
use korri_n2k::protocol::transport::traits::korri_timer::{Clock, TokioTimer};
use shared_core::publisher::publish;
use shared_core::samples::{AcInput, Depth, EngineDynamic, EngineRapid, Position};
use socketcan_node::{SocketCanBus, identity, iso_name};

#[tokio::main]
async fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let interface = arguments.next().unwrap_or_else(|| "can0".to_string());
    let id_a_num = arguments
        .next()
        .or_else(|| std::env::var("MULTI_ID_A").ok())
        .unwrap_or_else(|| "3".to_string());
    let id_b_num = arguments
        .next()
        .or_else(|| std::env::var("MULTI_ID_B").ok())
        .unwrap_or_else(|| "4".to_string());
    let id_a = identity(&id_a_num)?;
    let id_b = identity(&id_b_num)?;

    println!(
        "opening {interface} with two Controller Applications: IDENTITY_{id_a_num} and IDENTITY_{id_b_num}"
    );

    let bus = SocketCanBus::open(&interface)?;
    let name_a = iso_name(id_a);
    let name_b = iso_name(id_b);
    println!(
        "CA 0: ISO NAME 0x{:016X}, strategy {:?}",
        name_a.raw(),
        id_a.strategy
    );
    println!(
        "CA 1: ISO NAME 0x{:016X}, strategy {:?}",
        name_b.raw(),
        id_b.strategy
    );

    let manager = AddressManager::with_controllers(
        bus,
        TokioTimer::new(),
        [(name_a, id_a.strategy), (name_b, id_b.strategy)],
    )
    .map_err(|fault| anyhow::anyhow!("{fault}"))
    .context("controller NAMEs and strategies must be valid and distinct")?;

    let parts = AddressService::new(manager, 4, 64).into_multi_parts();
    let [Some(handle_a), Some(handle_b)] = parts.handles else {
        unreachable!("command channels were requested");
    };
    let mut frames = parts.frames.expect("a frame channel was requested");

    tokio::spawn(async move {
        if let Err(error) = parts.runner.drive().await {
            eprintln!("address management stopped: {error:?}");
        }
    });

    // Controller Application 0: navigation & hull sensors
    let handle_a = Arc::new(handle_a);
    tokio::spawn(publish(handle_a.clone(), Position::new()));
    tokio::spawn(publish(handle_a, Depth::new()));

    // Controller Application 1: propulsion & power (includes Fast Packet PGNs)
    let handle_b = Arc::new(handle_b);
    tokio::spawn(publish(handle_b.clone(), AcInput::new()));
    tokio::spawn(publish(handle_b.clone(), EngineRapid::new()));
    tokio::spawn(publish(handle_b, EngineDynamic::new()));

    let mut assembler = FastPacketAssembler::with_pgns(FAST_PACKET_PGNS_ALL);
    let clock = TokioTimer::new();

    while let Some(frame) = frames.recv().await {
        let pgn = frame.id.pgn();
        let source = frame.id.source_address();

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
