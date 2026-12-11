mod garden;

use garden::{next_day, Plant};

fn main() {
    let mut garden = vec![
        Plant::new("fern", 2),
        Plant::new("cactus", 14),
        Plant::new("basil", 1),
    ];

    for day in 1..=3 {
        next_day(&mut garden);
        for plant in garden.iter_mut() {
            if plant.is_thirsty() {
                println!("day {day}: watering the {}", plant.name);
                plant.water();
            }
        }
    }

    let thirsty: u32 = count_thirsty(&garden);
    println!("{thirsty} plants still need water");
}

/// How many plants need water today.
fn count_thirsty(garden: &[Plant]) -> usize {
    garden.iter().filter(|plant| plant.is_thirsty()).count()
}
