//! MPTCP and SMC sockets are refused too.
use std::{io, mem::offset_of, ptr, sync::LazyLock};

pub(super) fn filter() -> Option<&'static [libc::sock_filter]> {
    static FILTER: LazyLock<Option<Vec<libc::sock_filter>>> = LazyLock::new(|| {
        // SAFETY: a null program probes the operation without installing a filter.
        let result = unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                0,
                ptr::null::<libc::sock_fprog>(),
            )
        };
        if result == -1
            && matches!(
                io::Error::last_os_error().raw_os_error(),
                Some(libc::ENOSYS | libc::EINVAL)
            )
        {
            eprintln!("This kernel cannot refuse MPTCP and SMC sockets to agents with seccomp.");
            return None;
        }
        Some(program())
    });
    FILTER.as_deref()
}

fn program() -> Vec<libc::sock_filter> {
    use libc::{BPF_ABS, BPF_ALU, BPF_AND, BPF_JEQ, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W};

    const X86_64: u32 = 0xc000_003e;
    const I386: u32 = 0x4000_0003;
    const AARCH64: u32 = 0xc000_00b7;
    const ARM: u32 = 0x4000_0028;
    const X32_BIT: u32 = 0x4000_0000;
    const IO_URING_SETUP: u32 = 425;
    const SOCKETCALL: u32 = 102;
    const SYS_SOCKET: u32 = 1;
    const AF_SMC: u32 = 43;
    const IPPROTO_SMC: u32 = 256;

    let insn = |code: u32, k, jt, jf| libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let load = |offset: usize| insn(BPF_LD | BPF_W | BPF_ABS, offset as u32, 0, 0);
    let eq = |k, jt, jf| insn(BPF_JMP | BPF_JEQ | BPF_K, k, jt, jf);
    let ret = |k| insn(BPF_RET | BPF_K, k, 0, 0);
    let errno = |e| ret(libc::SECCOMP_RET_ERRNO | e as u32);
    let allow = ret(libc::SECCOMP_RET_ALLOW);
    let unsupported = errno(libc::EPROTONOSUPPORT);
    let args = offset_of!(libc::seccomp_data, args);

    let mut code = vec![load(offset_of!(libc::seccomp_data, arch))];
    for (arch, socket) in [(X86_64, 41), (I386, 359), (AARCH64, 198), (ARM, 281)] {
        let mut abi = vec![load(offset_of!(libc::seccomp_data, nr))];
        if arch == X86_64 {
            abi.push(insn(BPF_ALU | BPF_AND | BPF_K, !X32_BIT, 0, 0));
        }
        abi.extend([eq(IO_URING_SETUP, 0, 1), errno(libc::ENOSYS)]);
        if arch == I386 {
            // The socketcall argument array is behind a pointer. Refuse only
            // its socket subcall, leaving its other operations available.
            abi.extend([
                eq(SOCKETCALL, 0, 4),
                load(args),
                eq(SYS_SOCKET, 0, 1),
                unsupported,
                allow,
            ]);
        }
        abi.extend([
            eq(socket, 0, 9),
            // These audit architectures are little endian and socket takes ints.
            load(args),
            eq(AF_SMC, 0, 1),
            errno(libc::EAFNOSUPPORT),
            eq(libc::AF_INET as u32, 1, 0),
            eq(libc::AF_INET6 as u32, 0, 4),
            load(args + 2 * size_of::<u64>()),
            eq(libc::IPPROTO_MPTCP as u32, 1, 0),
            eq(IPPROTO_SMC, 0, 1),
            unsupported,
            allow,
        ]);
        code.push(eq(arch, 0, abi.len() as u8));
        code.extend(abi);
    }
    code.push(allow);
    code
}
