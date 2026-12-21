//! Self-test of per-app output routing: list audio apps, route one process to a device and read it back, then restore.
//! usage: route_test <pid> "<exact playback device name>"
fn main() {
    println!("apps with audio sessions:");
    for a in miclink_core::policy::audio_apps() { println!("  pid {:>6}  {}  ({})", a.pid, a.name, a.exe); }
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 { return; }
    let pid: u32 = args[1].parse().unwrap();
    let dev = miclink_core::devices::find(Some(&args[2]), true).unwrap();
    let id = miclink_core::devices::id_of(&dev);
    println!("before : {:?}", miclink_core::policy::get_app_endpoint(pid, true));
    println!("set    : {:?}", miclink_core::policy::set_app_endpoint(pid, Some(&id), true));
    println!("after  : {:?}", miclink_core::policy::get_app_endpoint(pid, true));
    println!("wanted : {id}");
    std::thread::sleep(std::time::Duration::from_secs(8));
    println!("restore: {:?}", miclink_core::policy::set_app_endpoint(pid, None, true));
    println!("final  : {:?}", miclink_core::policy::get_app_endpoint(pid, true));
}
