pub trait Shape {
    fn area(&self) -> u32;
}

pub struct Square {
    side: u32,
}

impl Square {
    pub fn new(side: u32) -> Self {
        Square { side }
    }
}

impl Shape for Square {
    fn area(&self) -> u32 {
        helper(self.side)
    }
}

fn helper(side: u32) -> u32 {
    side * side
}
