use super::*;

const STOP_GRACE: Duration = Duration::from_secs(45);

pub fn stop(id: &str) -> Result<(), String> {
    let slot = Runtime::global().slot(id);
    if slot.status() == Status::Stopped {
        return Ok(());
    }
    if slot.status() == Status::Starting {
        slot.update(|live| live.status = Status::Stopping);
        return kill(id);
    }
    *slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner()) = true;
    slot.update(|live| live.status = Status::Stopping);
    let started = *slot.pid.lock().unwrap_or_else(|p| p.into_inner());

    if slot.write_line("stop").is_err() {
        if started == 0 {
            return kill(id);
        }
        process::terminate(started);
    }
    std::thread::spawn(move || wait_then_kill(&slot, started));
    Ok(())
}

fn wait_then_kill(slot: &Arc<Slot>, started: u32) {
    {
        let deadline = Instant::now() + STOP_GRACE;
        while Instant::now() < deadline {
            if *slot.pid.lock().unwrap_or_else(|p| p.into_inner()) != started {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        if *slot.pid.lock().unwrap_or_else(|p| p.into_inner()) == started {
            process::kill(started);
        }
    }
}

pub fn kill(id: &str) -> Result<(), String> {
    let slot = Runtime::global().slot(id);
    *slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner()) = true;
    let pid = *slot.pid.lock().unwrap_or_else(|p| p.into_inner());
    if pid != 0 {
        process::kill(pid);
    }
    Ok(())
}

pub fn stop_all() {
    let running: Vec<String> = Runtime::global()
        .states()
        .into_iter()
        .filter(|l| l.status != Status::Stopped)
        .map(|l| l.id)
        .collect();
    for id in &running {
        let _ = stop(id);
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline
        && running
            .iter()
            .any(|id| Runtime::global().slot(id).status() != Status::Stopped)
    {
        std::thread::sleep(Duration::from_millis(300));
    }
}
