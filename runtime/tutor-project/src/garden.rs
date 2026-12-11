//! A garden of plants that each need watering every few days.

/// One plant, and how long since it was last watered.
pub struct Plant {
    pub name: String,
    /// How many days the plant can go without water.
    pub thirst: u32,
    pub days_dry: u32,
}

impl Plant {
    pub fn new(name: &str, thirst: u32) -> Plant {
        Plant {
            name: name.to_string(),
            thirst,
            days_dry: 0,
        }
    }

    /// Whether the plant needs water today.
    pub fn is_thirsty(&self) -> bool {
        self.days_dry >= self.thirst
    }

    pub fn water(&mut self) {
        self.days_dry = 0;
    }
}

/// Moves the whole garden on by one day.
pub fn next_day(garden: &mut [Plant]) {
    for plant in garden.iter_mut() {
        plant.days_dry += 1;
    }
}
