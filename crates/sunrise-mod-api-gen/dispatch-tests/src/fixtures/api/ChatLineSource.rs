#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatLineSource {
    Player,
    System,
    ClientSystem,
    Error,
}
