#![no_std]
#![no_main]

//! Two Controller Applications on one ESP32-C3 node, sharing one CAN bus.
//!
//! Both start at address 80 (`IDENTITY_3` and `IDENTITY_4`, both `Arbitrary`):
//! local loopback arbitrates them so `IDENTITY_3` keeps 80 and `IDENTITY_4`
//! moves to the next free address (81).

use defmt_rtt as _;
use embassy_executor::Spawner;
use esp_backtrace as _;

esp_bootloader_esp_idf::esp_app_desc!();
use esp32_c3::{
    app::{idle_forever, run_multi},
    manager_service, tasks,
};
use shared_core::instances::multi_identities;

#[esp_hal_embassy::main]
async fn main(spawner: Spawner) {
    let (runner, [handle_a, handle_b]) = run_multi(multi_identities());

    defmt::info!("MULTI_ADDRESS | two Controller Applications on one bus");

    spawner
        .spawn(manager_service::multi_address_manager_task(runner))
        .expect("spawn multi address manager");

    spawner
        .spawn(manager_service::address_status_task(handle_a))
        .expect("spawn address status A");

    spawner
        .spawn(manager_service::address_status_task(handle_b))
        .expect("spawn address status B");

    // Controller Application A (IDENTITY_3): navigation & hull sensors
    spawner
        .spawn(tasks::position_129025::task_position_129025(handle_a))
        .expect("spawn position task");

    spawner
        .spawn(tasks::depth_128267::task_depth_128267(handle_a))
        .expect("spawn depth task");

    // Controller Application B (IDENTITY_4): propulsion & power
    spawner
        .spawn(tasks::ac_input_127503::task_ac_input_127503(handle_b))
        .expect("spawn ac_input task");

    spawner
        .spawn(tasks::engine_127488::task_engine_127488(handle_b))
        .expect("spawn engine_488 task");

    spawner
        .spawn(tasks::engine_127489::task_engine_127489(handle_b))
        .expect("spawn engine_489 task");

    idle_forever().await;
}
