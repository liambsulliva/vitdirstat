use std::sync::Mutex;

use vitasdk_sys::{scePowerGetArmClockFrequency, scePowerGetBusClockFrequency, scePowerSetArmClockFrequency, scePowerSetBusClockFrequency};

use crate::log::log;

struct State {
    scans: usize,
    arm: Option<i32>,
    bus: Option<i32>,
}

static STATE: Mutex<State> = Mutex::new(State { scans: 0, arm: None, bus: None });

pub(super) struct ScanClocks(());

impl ScanClocks {
    pub fn raise() -> Self {
        let mut state = super::lock(&STATE);
        state.scans += 1;
        if state.scans == 1 {
            unsafe {
                let arm = scePowerGetArmClockFrequency();
                let bus = scePowerGetBusClockFrequency();
                if (1..444).contains(&arm) && scePowerSetArmClockFrequency(444) == 0 {
                    state.arm = Some(arm);
                }
                if (1..222).contains(&bus) && scePowerSetBusClockFrequency(222) == 0 {
                    state.bus = Some(bus);
                }
                log!("scan clocks: ARM {arm} to {} MHz, bus {bus} to {} MHz", scePowerGetArmClockFrequency(), scePowerGetBusClockFrequency());
            }
        }
        Self(())
    }
}

impl Drop for ScanClocks {
    fn drop(&mut self) {
        let mut state = super::lock(&STATE);
        state.scans -= 1;
        if state.scans == 0 {
            unsafe {
                if let Some(bus) = state.bus.take() {
                    if scePowerGetBusClockFrequency() == 222 {
                        scePowerSetBusClockFrequency(bus);
                    }
                }
                if let Some(arm) = state.arm.take() {
                    if scePowerGetArmClockFrequency() == 444 {
                        scePowerSetArmClockFrequency(arm);
                    }
                }
                log!("after scan: ARM {} MHz, bus {} MHz", scePowerGetArmClockFrequency(), scePowerGetBusClockFrequency());
            }
        }
    }
}
