#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstCheck;

pub mod repair {
    use std::collections::HashMap;

    use crate::vendor::core::repair::{Omitted, Source};

    #[derive(Clone, Debug, Default)]
    pub struct Committed {
        pub omitted: Vec<Omitted>,
        pub listed: HashMap<String, Source>,
    }
}
