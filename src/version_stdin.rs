use std::fs::File;
use std::io::{self, ErrorKind, Read};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InputError {
    Unreadable,
    Oversized,
    Malformed,
}

pub(crate) fn unbuffered(stdin: &io::Stdin) -> Result<File, InputError> {
    // Bypass Stdin's buffered reader so no bytes beyond the overflow probe are read.
    #[cfg(unix)]
    let handle = {
        use std::os::fd::AsFd;
        stdin.as_fd().try_clone_to_owned()
    };
    #[cfg(windows)]
    let handle = {
        use std::os::windows::io::AsHandle;
        stdin.as_handle().try_clone_to_owned()
    };
    handle.map(File::from).map_err(|_| InputError::Unreadable)
}

pub(crate) fn read_bounded(
    mut input: impl Read,
    buffer_with_probe: &mut [u8],
) -> Result<&[u8], InputError> {
    let mut filled = 0;
    while filled < buffer_with_probe.len() {
        match input.read(&mut buffer_with_probe[filled..]) {
            Ok(0) => return Ok(&buffer_with_probe[..filled]),
            Ok(count) => filled += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(InputError::Unreadable),
        }
    }
    Err(InputError::Oversized)
}
