use std::process::Command;

pub fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

pub fn kill(pid: u32) {
    use sysinfo::{Pid, ProcessesToUpdate, System};
    let mut system = System::new();
    let pid = Pid::from_u32(pid);
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    if let Some(process) = system.process(pid) {
        process.kill();
    }
}

pub fn terminate(pid: u32) {
    #[cfg(unix)]
    {
        let sent = Command::new("kill").args(["-TERM", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false);
        if sent {
            return;
        }
    }
    kill(pid);
}

pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut command = Command::new("taskkill");
        let _ = quiet(command.args(["/PID", &pid.to_string(), "/T", "/F"])).output();
    }
    #[cfg(not(windows))]
    {
        use sysinfo::{Pid, ProcessesToUpdate, System};
        let mut system = System::new();
        system.refresh_processes(ProcessesToUpdate::All, true);
        let mut found = vec![Pid::from_u32(pid)];
        let mut next = 0;
        while next < found.len() {
            let parent = found[next];
            for (child, process) in system.processes() {
                if process.parent() == Some(parent) && !found.contains(child) {
                    found.push(*child);
                }
            }
            next += 1;
        }
        for id in found.iter().rev() {
            if let Some(process) = system.process(*id) {
                process.kill();
            }
        }
    }
    kill(pid);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Stdio;
    use sysinfo::{Pid, ProcessesToUpdate, System};

    fn alive(pid: u32) -> bool {
        let mut system = System::new();
        let id = Pid::from_u32(pid);
        system.refresh_processes(ProcessesToUpdate::Some(&[id]), true);
        system.process(id).is_some_and(|p| !matches!(p.status(), sysinfo::ProcessStatus::Zombie))
    }

    #[test]
    fn kill_tree_ends_the_children_too() {
        let mut parent = Command::new("sh")
            .args(["-c", "sleep 300 & echo $! ; wait"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(parent.stdout.take().unwrap()), &mut line).unwrap();
        let child: u32 = line.trim().parse().unwrap();
        assert!(alive(child));
        kill_tree(parent.id());
        let _ = parent.wait();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!alive(child));
    }
}
