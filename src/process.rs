//! What macOS tells about a running process of the same user.

use std::{
    ffi::{CStr, OsStr, c_int, c_void},
    mem,
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr,
};

pub struct Process {
    pub parent: c_int,
    pub name: String,
    /// In seconds since 1970.
    pub started: u64,
}

/// Asks the kernel about a process. `None` when it is gone or belongs to someone else.
fn query<T>(process: c_int, flavor: c_int) -> Option<T> {
    // SAFETY: both structures used with this function are plain C data, for which all
    // zeros is a valid value.
    let mut info: T = unsafe { mem::zeroed() };
    let size = mem::size_of::<T>() as c_int;
    // SAFETY: the buffer is `size` bytes long and writable.
    let written =
        unsafe { libc::proc_pidinfo(process, flavor, 0, (&raw mut info).cast::<c_void>(), size) };
    (written == size).then_some(info)
}

pub fn info(process: c_int) -> Option<Process> {
    let info: libc::proc_bsdinfo = query(process, libc::PROC_PIDTBSDINFO)?;
    // SAFETY: the kernel ends both names with a zero byte within the array.
    let name = unsafe { CStr::from_ptr(info.pbi_comm.as_ptr()) };
    Some(Process {
        parent: info.pbi_ppid as c_int,
        name: name.to_string_lossy().into_owned(),
        started: info.pbi_start_tvsec,
    })
}

/// The processes that work together with the one that leads `group`, and that one itself.
pub fn members(group: c_int) -> Vec<c_int> {
    // More than one line of commands has. Those that do not fit are left out.
    let mut members = [0; 64];
    // SAFETY: the buffer is as long as the size says, and writable.
    let count = unsafe {
        libc::proc_listpgrppids(
            group,
            members.as_mut_ptr().cast(),
            mem::size_of_val(&members) as c_int,
        )
    };
    let count = usize::try_from(count).unwrap_or(0).min(members.len());
    members[..count].to_vec()
}

pub fn directory(process: c_int) -> Option<PathBuf> {
    let info: libc::proc_vnodepathinfo = query(process, libc::PROC_PIDVNODEPATHINFO)?;
    // SAFETY: `vip_path` is a zero-terminated path of at most MAXPATHLEN bytes.
    let path = unsafe { CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast()) };
    let path = PathBuf::from(OsStr::from_bytes(path.to_bytes()));
    path.is_absolute().then_some(path)
}

/// The command line the process was started with, beginning with the program.
pub fn arguments(process: c_int) -> Option<Vec<String>> {
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, process];
    let mut read = |buffer: *mut c_void, size: &mut usize| {
        // SAFETY: `name` has three parts, and `buffer` is null or `size` bytes long.
        let result =
            unsafe { libc::sysctl(name.as_mut_ptr(), 3, buffer, size, ptr::null_mut(), 0) };
        (result == 0).then_some(())
    };
    let mut size = 0;
    read(ptr::null_mut(), &mut size)?;
    let mut buffer = vec![0_u8; size];
    read(buffer.as_mut_ptr().cast(), &mut size)?;
    buffer.truncate(size);
    parse_arguments(&buffer)
}

/// The kernel writes the number of arguments, the path of the program, some zero bytes,
/// and then the arguments and the environment, each with a zero byte at the end.
fn parse_arguments(buffer: &[u8]) -> Option<Vec<String>> {
    let (count, rest) = buffer.split_first_chunk()?;
    let count = usize::try_from(c_int::from_ne_bytes(*count)).ok()?;
    let path_end = rest.iter().position(|byte| *byte == 0)?;
    let rest = &rest[path_end..];
    let start = rest.iter().position(|byte| *byte != 0)?;
    let arguments: Vec<String> = rest[start..]
        .split(|byte| *byte == 0)
        .take(count)
        .map(|argument| String::from_utf8_lossy(argument).into_owned())
        .collect();
    (arguments.len() == count).then_some(arguments)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn reads_the_command_line_of_a_program() {
        let mut child = Command::new("/bin/sleep").args(["5", "0"]).spawn().unwrap();
        let process = child.id() as c_int;
        assert_eq!(arguments(process).unwrap(), ["/bin/sleep", "5", "0"]);
        assert_eq!(info(process).unwrap().parent, std::process::id() as c_int);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(arguments(process), None);
    }

    #[test]
    fn understands_empty_arguments_and_cut_off_data() {
        let mut data = 3_i32.to_ne_bytes().to_vec();
        data.extend(b"/bin/a\0\0\0\0a\0\0b c\0HOME=/x\0");
        assert_eq!(parse_arguments(&data).unwrap(), ["a", "", "b c"]);
        assert_eq!(parse_arguments(&data[..12]), None);
        assert_eq!(parse_arguments(&[]), None);
    }
}
