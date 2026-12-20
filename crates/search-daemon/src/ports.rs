//! Read local TCP listeners only. No sockets are opened.
use std::net::{Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::{
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
};

pub(crate) fn listeners() -> (Vec<(String, u16, u32)>, bool) {
    let mut result = Vec::new();
    let mut degraded = false;
    for af in [AF_INET, AF_INET6] {
        let mut bytes = 0;
        // SAFETY: Windows returns the required size when the buffer is null.
        unsafe {
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut bytes,
                0,
                af.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
        }
        if !(4..=4 * 1024 * 1024).contains(&bytes) {
            degraded = true;
            continue;
        }
        let mut data = vec![0u32; (bytes as usize).div_ceil(4)];
        // SAFETY: data has at least bytes writable bytes and DWORD alignment.
        if unsafe {
            GetExtendedTcpTable(
                data.as_mut_ptr().cast(),
                &mut bytes,
                0,
                af.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        } != 0
        {
            degraded = true;
            continue;
        }
        let count = data[0] as usize;
        let size = if af == AF_INET {
            size_of::<MIB_TCPROW_OWNER_PID>()
        } else {
            size_of::<MIB_TCP6ROW_OWNER_PID>()
        };
        if count > (data.len() - 1) * 4 / size {
            degraded = true;
            continue;
        }
        for i in 0..count.min(4096) {
            let start = data[1..].as_ptr().cast::<u8>().wrapping_add(i * size);
            // SAFETY: count and row stride checked against the allocated v4/v6 table.
            let (addr, port, pid) = unsafe {
                if af == AF_INET {
                    let r = start.cast::<MIB_TCPROW_OWNER_PID>().read_unaligned();
                    (
                        Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes()).to_string(),
                        r.dwLocalPort,
                        r.dwOwningPid,
                    )
                } else {
                    let r = start.cast::<MIB_TCP6ROW_OWNER_PID>().read_unaligned();
                    (
                        format!("[{}%{}]", Ipv6Addr::from(r.ucLocalAddr), r.dwLocalScopeId),
                        r.dwLocalPort,
                        r.dwOwningPid,
                    )
                }
            };
            result.push((addr, u16::from_be(port as u16), pid));
        }
        degraded |= count > 4096;
    }
    (result, degraded)
}
