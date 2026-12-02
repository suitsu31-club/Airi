//! Background reactors: ending a member's sessions when the member is
//! suspended or deleted ([`member_lifecycle`]), and deleting the sessions
//! that ran out ([`session_expiry`]).

pub mod member_lifecycle;
pub mod session_expiry;
