#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    pub seq: u64,
    pub expires: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToastHold {
    pub seq: u64,
    pub since: f64,
}

pub const TOAST_LIFETIME: f64 = 5.0;
pub const MAX_TOASTS: usize = 4;
