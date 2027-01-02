mod shapes;

use shapes::{Shape, Square as Tile};

pub fn total(count: usize) -> u32 {
    let tile = Tile::new(3);
    let areas = vec![tile.area(); count];
    println!("{}", describe(&tile));
    areas.iter().sum()
}

fn describe(shape: &dyn Shape) -> String {
    format!("{} units", shape.area())
}
