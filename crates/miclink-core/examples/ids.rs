fn main() {
    for d in miclink_core::devices::list().unwrap() {
        println!("{} | {} | in={} out={}", d.id, d.name, d.input, d.output);
    }
}
