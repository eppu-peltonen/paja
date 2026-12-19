//! Which tier a change is reviewed at: whether a path it touches is high risk, as the
//! standard's lists say (Leima's [`leima::kaava::is_high_risk`]).

pub(crate) use leima::kaava::{boundary_touched, is_high_risk, names_part};
