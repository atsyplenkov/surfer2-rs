#![expect(
    dead_code,
    reason = "Each integration test binary compiles a different subset of the shared fixture helpers"
)]

pub(crate) mod graph_match;
pub(crate) mod graphml;
pub(crate) mod oracle;
pub(crate) mod skip_inf;

pub(crate) fn index(id: u32) -> usize {
    usize::try_from(id).expect("fixture index fits in usize")
}
