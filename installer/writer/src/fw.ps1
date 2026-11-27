$ErrorActionPreference = 'Stop'
try {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    $OutputEncoding = [System.Text.Encoding]::UTF8
} catch {}

$disk = [int]$env:AOS_DISK
$part = [int]$env:AOS_PART
$offset = [uint64]$env:AOS_OFFSET
$size = [uint64]$env:AOS_SIZE
$sector = [uint64]$env:AOS_SECTOR
$guidText = $env:AOS_GUID
if ($sector -le 0) { $sector = 512 }
if (-not $guidText) {
    Write-Output 'error=缺少 ESP 分区 GUID'
    exit 1
}
$startLba = [uint64]($offset / $sector)
$partSectors = [uint64]($size / $sector)
$guidText = ([Guid]$guidText).ToString()

# Windows 没有 efibootmgr；bootmgr 的 BCD 项也无法指向任意 .efi（实测 0xc000007b）。
# 这里直接按 UEFI 规范写全局变量：Boot#### + BootOrder + BootNext。
$csharp = @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class AosFw {
    const string GUID = "{8be4df61-93ca-11d2-aa0d-00e098032b8c}";
    const uint ATTR = 7; // NV | BS | RT

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern uint GetFirmwareEnvironmentVariableW(string name, string guid, byte[] buffer, uint size);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetFirmwareEnvironmentVariableExW(string name, string guid, byte[] buffer, uint size, uint attributes);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool LookupPrivilegeValueW(string system, string name, out long luid);

    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    struct TokenPrivileges {
        public uint Count;
        public uint LuidLow;
        public int LuidHigh;
        public uint Attributes;
    }

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool AdjustTokenPrivileges(IntPtr token, bool disableAll, ref TokenPrivileges state, uint len, IntPtr previous, IntPtr returned);

    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();

    static string EnablePrivilege() {
        IntPtr token;
        if (!OpenProcessToken(GetCurrentProcess(), 0x28, out token))
            return "OpenProcessToken: " + Marshal.GetLastWin32Error();
        long luid;
        if (!LookupPrivilegeValueW(null, "SeSystemEnvironmentPrivilege", out luid))
            return "LookupPrivilegeValue: " + Marshal.GetLastWin32Error();
        TokenPrivileges tp = new TokenPrivileges();
        tp.Count = 1;
        tp.LuidLow = (uint)(luid & 0xffffffffL);
        tp.LuidHigh = (int)(luid >> 32);
        tp.Attributes = 2; // SE_PRIVILEGE_ENABLED
        if (!AdjustTokenPrivileges(token, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero))
            return "AdjustTokenPrivileges: " + Marshal.GetLastWin32Error();
        int assigned = Marshal.GetLastWin32Error();
        if (assigned == 1300) // ERROR_NOT_ALL_ASSIGNED
            return "缺少 SeSystemEnvironmentPrivilege（请以管理员身份运行）";
        return null;
    }

    static byte[] Get(string name) {
        uint n = GetFirmwareEnvironmentVariableW(name, GUID, null, 0);
        if (n == 0) {
            int err = Marshal.GetLastWin32Error();
            if (err != 122) return null; // ERROR_INSUFFICIENT_BUFFER
            n = 4096;
        }
        byte[] buf = new byte[n];
        uint got = GetFirmwareEnvironmentVariableW(name, GUID, buf, (uint)buf.Length);
        if (got == 0) return null;
        if (got != buf.Length) {
            byte[] exact = new byte[got];
            Array.Copy(buf, exact, got);
            return exact;
        }
        return buf;
    }

    static bool Set(string name, byte[] data) {
        return SetFirmwareEnvironmentVariableExW(name, GUID, data, (uint)data.Length, ATTR);
    }

    static string Describe(byte[] opt) {
        if (opt == null || opt.Length < 8) return null;
        int i = 6;
        StringBuilder sb = new StringBuilder();
        while (i + 1 < opt.Length) {
            char c = (char)(opt[i] | (opt[i + 1] << 8));
            i += 2;
            if (c == '\0') break;
            sb.Append(c);
        }
        return sb.ToString();
    }

    public static string Install(uint part, ulong startLba, ulong sectors, string partitionGuid) {
        string err = EnablePrivilege();
        if (err != null) return err;

        List<ushort> order = new List<ushort>();
        byte[] ord = Get("BootOrder");
        if (ord != null) {
            for (int i = 0; i + 1 < ord.Length; i += 2)
                order.Add((ushort)(ord[i] | (ord[i + 1] << 8)));
        }

        ushort number = 0xffff;
        foreach (ushort num in order) {
            string desc = Describe(Get("Boot" + num.ToString("X4")));
            if (desc != null && desc == "AOS Installer") { number = num; break; }
        }
        if (number == 0xffff) {
            for (ushort n = 0; n < 0x1000; n++) {
                if (Get("Boot" + n.ToString("X4")) == null) { number = n; break; }
            }
        }
        if (number == 0xffff) return "没有可用的 Boot#### 槽位";

        byte[] data = LoadOption("AOS Installer", DevicePath(part, startLba, sectors, partitionGuid));
        if (!Set("Boot" + number.ToString("X4"), data)) {
            int e = Marshal.GetLastWin32Error();
            return "写入 Boot" + number.ToString("X4") + " 失败（Win32 " + e + "）";
        }

        order.RemoveAll(x => x == number);
        order.Insert(0, number);
        byte[] newOrder = new byte[order.Count * 2];
        for (int i = 0; i < order.Count; i++) {
            newOrder[i * 2] = (byte)(order[i] & 0xff);
            newOrder[i * 2 + 1] = (byte)(order[i] >> 8);
        }
        Set("BootOrder", newOrder);

        byte[] next = new byte[] { (byte)(number & 0xff), (byte)(number >> 8) };
        if (!Set("BootNext", next))
            return "Boot#### 已创建，但写 BootNext 失败（固件只读？）";

        return "ok:" + number.ToString("X4");
    }

    static byte[] LoadOption(string desc, byte[] filePathList) {
        byte[] d = Encoding.Unicode.GetBytes(desc + "\0");
        byte[] b = new byte[6 + d.Length + filePathList.Length];
        b[0] = 1; // LOAD_OPTION_ACTIVE
        b[4] = (byte)(filePathList.Length & 0xff);
        b[5] = (byte)(filePathList.Length >> 8);
        Array.Copy(d, 0, b, 6, d.Length);
        Array.Copy(filePathList, 0, b, 6 + d.Length, filePathList.Length);
        return b;
    }

    static byte[] DevicePath(uint part, ulong startLba, ulong sectors, string partitionGuid) {
        byte[] hd = new byte[40];
        hd[0] = 0x04; hd[1] = 0x01;
        hd[2] = 40; hd[3] = 0;
        Put32(hd, 4, part);
        Put64(hd, 8, startLba);
        Put64(hd, 16, sectors);
        byte[] g = new Guid(partitionGuid).ToByteArray();
        Array.Copy(g, 0, hd, 24, 16);

        byte[] p = Encoding.Unicode.GetBytes("\\EFI\\BOOT\\BOOTX64.EFI\0");
        int flen = 4 + p.Length;
        byte[] fp = new byte[flen];
        fp[0] = 0x04; fp[1] = 0x04;
        fp[2] = (byte)(flen & 0xff); fp[3] = (byte)(flen >> 8);
        Array.Copy(p, 0, fp, 4, p.Length);

        byte[] end = new byte[] { 0x7f, 0xff, 0x04, 0x00 };
        byte[] all = new byte[hd.Length + fp.Length + end.Length];
        Array.Copy(hd, 0, all, 0, hd.Length);
        Array.Copy(fp, 0, all, hd.Length, fp.Length);
        Array.Copy(end, 0, all, hd.Length + fp.Length, end.Length);
        return all;
    }

    static void Put32(byte[] b, int o, uint v) {
        b[o] = (byte)(v & 0xff);
        b[o + 1] = (byte)((v >> 8) & 0xff);
        b[o + 2] = (byte)((v >> 16) & 0xff);
        b[o + 3] = (byte)((v >> 24) & 0xff);
    }

    static void Put64(byte[] b, int o, ulong v) {
        for (int i = 0; i < 8; i++) b[o + i] = (byte)((v >> (8 * i)) & 0xff);
    }
}
'@

try {
    Add-Type -TypeDefinition $csharp -Language CSharp -ErrorAction Stop
    $r = [AosFw]::Install([uint32]$part, [uint64]$startLba, [uint64]$partSectors, $guidText)
    if ($r -like 'ok:*') {
        Write-Output "bootnum=$($r.Substring(3))"
        Write-Output 'ok=1'
    } else {
        Write-Output "error=$r"
        exit 1
    }
} catch {
    Write-Output "error=$($_.Exception.Message)"
    exit 1
}
