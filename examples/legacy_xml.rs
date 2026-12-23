use genro_bag::{genro_tytx::Registry, Bag};
fn main() {
    let mut r = Registry::default();
    genro_bag::register_bag(&mut r).unwrap();
    let source = std::io::read_to_string(std::io::stdin()).unwrap();
    let data = Bag::from_xml(&r, &source).unwrap();
    print!("{}", data.to_legacy_xml().unwrap());
}
