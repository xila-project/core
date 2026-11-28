use bitflags::bitflags;

bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ReadyEvents: u16 {
        const READ = 1;
        const WRITE = 2;
        const ERROR = 4;
        const HANGUP = 8;
    }
}
