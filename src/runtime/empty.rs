use super::*;

const MAX_MINUTES: u32 = 60;
const TICK: Duration = Duration::from_secs(1);

pub(super) fn disarm(slot: &Slot) {
    if slot.live.lock().unwrap_or_else(|p| p.into_inner()).stop_when_empty.is_some() {
        slot.update(|live| live.stop_when_empty = None);
    }
}

pub fn stop_when_empty(id: &str, minutes: Option<u32>) -> Result<(), String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let slot = Runtime::global().slot(id);
    let Some(minutes) = minutes else {
        disarm(&slot);
        return Ok(());
    };
    if minutes > MAX_MINUTES {
        return Err(format!("The wait can be {MAX_MINUTES} minutes at most."));
    }
    if slot.status() != Status::Running {
        return Err("The server has to be running first.".into());
    }
    if slot.stdin.lock().unwrap_or_else(|p| p.into_inner()).is_none() {
        return Err("Reeve restarted while this server was running, so it can’t tell who is online. Restart the server first.".into());
    }
    let waiting = slot.live.lock().unwrap_or_else(|p| p.into_inner()).stop_when_empty.is_some();
    slot.update(|live| live.stop_when_empty = Some(minutes));
    if waiting {
        return Ok(());
    }
    let id = id.to_string();
    std::thread::spawn(move || {
        if !wait_until_empty(&slot, Duration::from_secs(60), TICK) {
            return;
        }
        if let Ok(meta) = meta::read(&id) {
            slot.line(&meta, "[Mineshire] Everyone left, so the server stops now.".into());
        }
        let _ = stop(&id);
    });
    Ok(())
}

fn wait_until_empty(slot: &Slot, minute: Duration, tick: Duration) -> bool {
    let mut empty_since: Option<Instant> = None;
    loop {
        std::thread::sleep(tick);
        let (minutes, empty) = {
            let live = slot.live.lock().unwrap_or_else(|p| p.into_inner());
            (live.stop_when_empty, live.status == Status::Running && live.players.is_empty())
        };
        let Some(minutes) = minutes else { return false };
        if !empty {
            empty_since = None;
        } else if empty_since.get_or_insert_with(Instant::now).elapsed() >= minute * minutes {
            return true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(200);
    const FAST: Duration = Duration::from_millis(5);

    fn armed(players: &[&str]) -> Arc<Slot> {
        let slot = Runtime::default().slot("empty-test");
        slot.update(|live| {
            live.status = Status::Running;
            live.stop_when_empty = Some(1);
            live.players = players.iter().map(|p| p.to_string()).collect();
        });
        slot
    }

    fn waiting(slot: &Arc<Slot>) -> std::thread::JoinHandle<bool> {
        let slot = slot.clone();
        std::thread::spawn(move || wait_until_empty(&slot, SHORT, FAST))
    }

    #[test]
    fn it_waits_for_the_last_player_and_then_a_little_longer() {
        let slot = armed(&["Steve", "Alex"]);
        let wait = waiting(&slot);
        slot.update(|live| live.players.retain(|p| p != "Alex"));
        std::thread::sleep(SHORT * 2);
        assert!(!wait.is_finished());
        slot.update(|live| live.players.clear());
        let left = Instant::now();
        assert!(wait.join().unwrap());
        assert!(left.elapsed() >= SHORT - FAST);
    }

    #[test]
    fn someone_coming_back_starts_the_wait_again() {
        let slot = armed(&[]);
        let wait = waiting(&slot);
        std::thread::sleep(SHORT / 4);
        slot.update(|live| live.players.push("Steve".into()));
        std::thread::sleep(SHORT * 2);
        assert!(!wait.is_finished());
        slot.update(|live| live.players.clear());
        assert!(wait.join().unwrap());
    }

    #[test]
    fn the_chosen_wait_counts_and_can_change_while_waiting() {
        let slot = armed(&[]);
        slot.update(|live| live.stop_when_empty = Some(60));
        let wait = waiting(&slot);
        std::thread::sleep(SHORT * 2);
        assert!(!wait.is_finished());
        slot.update(|live| live.stop_when_empty = Some(0));
        assert!(wait.join().unwrap());
        assert!(stop_when_empty("empty-long", Some(MAX_MINUTES + 1)).is_err());
    }

    #[test]
    fn switching_it_off_ends_the_wait() {
        let slot = armed(&[]);
        let wait = waiting(&slot);
        disarm(&slot);
        assert!(!wait.join().unwrap());
    }

    #[test]
    fn a_server_that_starts_again_after_a_crash_is_not_empty_until_it_runs() {
        let slot = armed(&[]);
        slot.update(|live| live.status = Status::Starting);
        let wait = waiting(&slot);
        std::thread::sleep(SHORT * 2);
        assert!(!wait.is_finished());
        slot.update(|live| live.status = Status::Running);
        assert!(wait.join().unwrap());
    }

    #[test]
    fn a_stopped_server_refuses_and_a_stop_switches_it_off() {
        assert!(stop_when_empty("empty-stopped", Some(1)).is_err());
        let slot = Runtime::global().slot("empty-stop");
        slot.update(|live| {
            live.status = Status::Running;
            live.stop_when_empty = Some(1);
        });
        assert!(stop_when_empty("empty-stop", Some(1)).is_err());
        let _ = stop("empty-stop");
        assert!(slot.live.lock().unwrap().stop_when_empty.is_none());
        Runtime::global().forget("empty-stop");
    }
}
