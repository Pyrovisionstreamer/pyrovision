// Pyrovision: files and folders by handle, never through a link, for the scripts the MSI runs as
// SYSTEM (factory-reset-appdata.ps1, move-engine-state.ps1). C# 5, compiled at build time into
// pyrovision-safe-fs.dll (build_safe_fs.ps1, cmake target pyrovision_safe_fs), installed beside
// the scripts in Program Files and loaded by its full path: nothing is compiled on the user's PC.
// The setup EXE and the uninstaller compile this source in too (build_bootstrapper.ps1), for the
// elevated cleanup of ProgramData's cache folders after the MSI (and so this DLL) is gone.
//
// A path names a folder only once: its handle is opened with FILE_FLAG_OPEN_REPARSE_POINT and
// checked (not a link, and the folder the handle reached is the path asked for, so no link above
// it led elsewhere). Everything below it is opened relative to the parent's handle (NtCreateFile
// with RootDirectory, FILE_OPEN_REPARSE_POINT), looked at through its own handle (attributes,
// owner, link count), and deleted through that same handle (FileDispositionInfo). A folder or link
// swapped in after a check is never followed: the handle already open is the one acted on. A
// folder is held open without FILE_SHARE_DELETE while it is used, so nobody renames it meanwhile.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Pyrovision {
  public static class SafeFs {
    // RemoveIn's rules, combined with |
    public const int PlainFilesOnly = 1;  // only a plain file (no folder, no link) owned by SYSTEM or Administrators
    public const int RefuseLinks = 2;     // any link (or a file with more than one name) fails, the tree is looked at first
    public const int AdminOwnedOnly = 4;  // every entry owned by SYSTEM or Administrators, else nothing is deleted

    const uint DELETE = 0x00010000, READ_CONTROL = 0x00020000, WRITE_DAC = 0x00040000, WRITE_OWNER = 0x00080000;
    const uint SYNCHRONIZE = 0x00100000;
    const uint FILE_LIST_DIRECTORY = 0x0001, FILE_READ_DATA = 0x0001;
    const uint FILE_READ_ATTRIBUTES = 0x0080, FILE_WRITE_ATTRIBUTES = 0x0100;
    const uint FILE_SHARE_READ = 1, FILE_SHARE_WRITE = 2;
    const uint OPEN_EXISTING = 3;
    const uint FILE_FLAG_BACKUP_SEMANTICS = 0x02000000, FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
    const uint FILE_OPEN = 1, FILE_OPEN_IF = 3, FILE_DIRECTORY_FILE = 0x00000001;
    const uint FILE_SYNCHRONOUS_IO_NONALERT = 0x00000020, FILE_OPEN_FOR_BACKUP_INTENT = 0x00004000;
    const uint FILE_OPEN_REPARSE_POINT = 0x00200000;
    const uint OBJ_CASE_INSENSITIVE = 0x40;
    const uint ATTR_READONLY = 0x1, ATTR_DIRECTORY = 0x10, ATTR_NORMAL = 0x80, ATTR_REPARSE_POINT = 0x400;
    const int FileBasicInfo = 0, FileStandardInfo = 1, FileRenameInfo = 3, FileDispositionInfo = 4, FileAttributeTagInfo = 9;
    const int FileFullDirectoryInfo = 14, FileFullDirectoryRestartInfo = 15, FileDispositionInfoEx = 21;
    const int ERROR_INVALID_FUNCTION = 1, ERROR_FILE_NOT_FOUND = 2, ERROR_PATH_NOT_FOUND = 3;
    const int ERROR_NO_MORE_FILES = 18, ERROR_NOT_SUPPORTED = 50, ERROR_INVALID_PARAMETER = 87;
    const int STATUS_OBJECT_NAME_NOT_FOUND = unchecked((int)0xC0000034);
    const int STATUS_OBJECT_PATH_NOT_FOUND = unchecked((int)0xC000003A);
    const int SE_FILE_OBJECT = 1;
    const uint OWNER_SECURITY_INFORMATION = 1, DACL_SECURITY_INFORMATION = 4;
    const uint PROTECTED_DACL_SECURITY_INFORMATION = 0x80000000, UNPROTECTED_DACL_SECURITY_INFORMATION = 0x20000000;
    const int SE_TAKE_OWNERSHIP_PRIVILEGE = 9, SE_BACKUP_PRIVILEGE = 17, SE_RESTORE_PRIVILEGE = 18;
    const int FullControl = 0x001F01FF, ReadAndExecute = 0x001200A9;

    [StructLayout(LayoutKind.Sequential)]
    struct UNICODE_STRING { public ushort Length; public ushort MaximumLength; public IntPtr Buffer; }

    [StructLayout(LayoutKind.Sequential)]
    struct OBJECT_ATTRIBUTES {
      public int Length; public IntPtr RootDirectory; public IntPtr ObjectName; public uint Attributes;
      public IntPtr SecurityDescriptor; public IntPtr SecurityQualityOfService;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct IO_STATUS_BLOCK { public IntPtr Status; public IntPtr Information; }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetFileInformationByHandleEx(SafeFileHandle handle, int infoClass, IntPtr buffer, uint size);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass, IntPtr buffer, uint size);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder path, uint size, uint flags);

    [DllImport("advapi32.dll")]
    static extern uint GetSecurityInfo(SafeFileHandle handle, int objectType, uint info, out IntPtr owner, IntPtr group, IntPtr dacl, IntPtr sacl, out IntPtr descriptor);

    [DllImport("kernel32.dll")]
    static extern IntPtr LocalFree(IntPtr memory);

    [DllImport("advapi32.dll")]
    static extern uint SetSecurityInfo(SafeFileHandle handle, int objectType, uint info, IntPtr owner, IntPtr group, IntPtr dacl, IntPtr sacl);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool SetKernelObjectSecurity(SafeFileHandle handle, uint info, byte[] descriptor);

    [DllImport("ntdll.dll")]
    static extern int RtlAdjustPrivilege(int privilege, bool enable, bool currentThread, out bool wasEnabled);

    [DllImport("ntdll.dll")]
    static extern int NtCreateFile(out SafeFileHandle handle, uint access, ref OBJECT_ATTRIBUTES attributes, out IO_STATUS_BLOCK status,
                                   IntPtr allocationSize, uint fileAttributes, uint share, uint disposition, uint options, IntPtr ea, uint eaLength);

    [DllImport("ntdll.dll")]
    static extern int RtlNtStatusToDosError(int status);

    // FileRenameInformation (10): kernel32's SetFileInformationByHandle(FileRenameInfo) refuses a
    // RootDirectory (ERROR_INVALID_PARAMETER), so a rename into a folder held by its handle goes here
    [DllImport("ntdll.dll")]
    static extern int NtSetInformationFile(SafeFileHandle handle, out IO_STATUS_BLOCK status, IntPtr buffer, uint length, int infoClass);

    // The Win32 code stays in HResult (0x8007xxxx), so a caller can tell ERROR_NOT_SAME_DEVICE apart
    static IOException Fail(string what, int error) {
      return new IOException(what + ": " + new Win32Exception(error).Message, unchecked((int)0x80070000) | (error & 0xFFFF));
    }

    static string Full(string path) {
      return Path.GetFullPath(path).TrimEnd('\\');
    }

    // The folder a path names, opened without following it: null when it isn't there; an error
    // when it is a link, a file, or reached through a link (its final path is another one).
    public static SafeFileHandle OpenFolder(string path) {
      string full = Full(path);
      SafeFileHandle handle = CreateFileW(full, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE,
                                          FILE_SHARE_READ | FILE_SHARE_WRITE, IntPtr.Zero, OPEN_EXISTING,
                                          FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, IntPtr.Zero);
      if (handle.IsInvalid) {
        int error = Marshal.GetLastWin32Error();
        handle.Dispose();
        if (error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND) return null;
        throw Fail("opening " + full, error);
      }
      try {
        uint attributes = Attributes(handle);
        if ((attributes & ATTR_REPARSE_POINT) != 0) throw new IOException(full + " is a link");
        if ((attributes & ATTR_DIRECTORY) == 0) throw new IOException(full + " is not a folder");
        string reached = FinalPath(handle);
        if (!string.Equals(reached, full, StringComparison.OrdinalIgnoreCase)) {
          throw new IOException(full + " leads to " + reached + " (a link on the way)");
        }
        return handle;
      } catch {
        handle.Dispose();
        throw;
      }
    }

    // The folder below an open top folder, each part opened relative to the one above: never a
    // link, and every part below the top owned by SYSTEM or Administrators (a folder anyone else
    // owns is never entered). null when a part isn't there.
    public static SafeFileHandle OpenBelow(string top, string folder) {
      string topFull = Full(top), folderFull = Full(folder);
      string rest;
      if (string.Equals(topFull, folderFull, StringComparison.OrdinalIgnoreCase)) {
        rest = "";
      } else if (folderFull.StartsWith(topFull + "\\", StringComparison.OrdinalIgnoreCase)) {
        rest = folderFull.Substring(topFull.Length + 1);
      } else {
        throw new IOException(folderFull + " is not below " + topFull);
      }
      SafeFileHandle current = OpenFolder(topFull);
      if (current == null) return null;
      string at = topFull;
      foreach (string part in rest.Split(new[] { '\\' }, StringSplitOptions.RemoveEmptyEntries)) {
        SafeFileHandle next;
        try {
          next = OpenIn(current, part, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | READ_CONTROL);
        } finally {
          current.Dispose();
        }
        at = at + "\\" + part;
        if (next == null) return null;
        try {
          uint attributes = Attributes(next);
          if ((attributes & ATTR_REPARSE_POINT) != 0) throw new IOException(at + " is a link");
          if ((attributes & ATTR_DIRECTORY) == 0) throw new IOException(at + " is not a folder");
          if (!OwnedByAdministrators(next)) throw new IOException(at + " is owned by " + Owner(next) + ", not SYSTEM or Administrators");
        } catch {
          next.Dispose();
          throw;
        }
        current = next;
      }
      return current;
    }

    // SecureAdminFolder's refusals (nothing was changed)
    public const string RefusedLink = "link";    // a link (a junction, a symbolic link), not a folder
    public const string RefusedOwner = "owner";  // owned by another account than SYSTEM or Administrators

    // The folder `folder` below an open top folder (ProgramData), made admin-only through one handle
    // (review of track W, M1: the setup's cache folders, elevated). Its parent is opened as
    // OpenBelow does (from `top`, never through a link, every part below `top` owned by SYSTEM or
    // Administrators); the folder itself is opened relative to that handle without following it
    // (FILE_OPEN_REPARSE_POINT), made with `descriptor` (self-relative: owner and protected list)
    // when it isn't there; then on that same handle: a folder, not a link, owned by SYSTEM or
    // Administrators, and its list set to the descriptor's, protected (SetSecurityInfo, which, as
    // the setup's SetAccessControl did, passes the inheritable entries on to what is in it). A
    // folder or link swapped in after a check is never the one changed. Held without
    // FILE_SHARE_DELETE meanwhile. Returns null when done, else RefusedLink or RefusedOwner; errors
    // (a file there, a link above, a part above it someone else owns) throw.
    public static string SecureAdminFolder(string top, string folder, byte[] descriptor) {
      if (descriptor == null) throw new ArgumentNullException("descriptor");
      string full = Full(folder);
      string parentPath = Path.GetDirectoryName(full), name = Path.GetFileName(full);
      if (string.IsNullOrEmpty(parentPath) || string.IsNullOrEmpty(name)) throw new IOException(full + " has no parent folder");
      using (SafeFileHandle parent = OpenBelow(top, parentPath)) {
        if (parent == null) throw new IOException(parentPath + " isn't there");
        using (SafeFileHandle handle = CreateFolderIn(parent, name, descriptor)) {
          uint attributes = Attributes(handle);
          if ((attributes & ATTR_REPARSE_POINT) != 0) return RefusedLink;
          if ((attributes & ATTR_DIRECTORY) == 0) throw new IOException(full + " is not a folder");
          if (!OwnedByAdministrators(handle)) return RefusedOwner;
          SetProtectedList(handle, descriptor, full);
          return null;
        }
      }
    }

    // The entry `name` of an open folder, opened without following it, or made as a folder with
    // `descriptor` when it isn't there (FILE_OPEN_IF): a link or a folder that is there is opened
    // as it is (the caller looks at it), a file there fails (FILE_DIRECTORY_FILE).
    static SafeFileHandle CreateFolderIn(SafeFileHandle folder, string name, byte[] descriptor) {
      if (string.IsNullOrEmpty(name) || name == "." || name == ".." || name.IndexOfAny(new[] { '\\', '/', ':', '*', '?' }) >= 0) {
        throw new ArgumentException("not a single name: " + name);
      }
      IntPtr text = Marshal.StringToHGlobalUni(name);
      IntPtr unicode = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(UNICODE_STRING)));
      IntPtr security = Marshal.AllocHGlobal(descriptor.Length);
      bool added = false;
      try {
        Marshal.Copy(descriptor, 0, security, descriptor.Length);
        var value = new UNICODE_STRING { Length = (ushort)(name.Length * 2), MaximumLength = (ushort)(name.Length * 2), Buffer = text };
        Marshal.StructureToPtr(value, unicode, false);
        folder.DangerousAddRef(ref added);
        var attributes = new OBJECT_ATTRIBUTES {
          Length = Marshal.SizeOf(typeof(OBJECT_ATTRIBUTES)), RootDirectory = folder.DangerousGetHandle(),
          ObjectName = unicode, Attributes = OBJ_CASE_INSENSITIVE, SecurityDescriptor = security
        };
        SafeFileHandle handle;
        IO_STATUS_BLOCK status;
        int result = NtCreateFile(out handle, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | READ_CONTROL | WRITE_DAC | SYNCHRONIZE,
                                  ref attributes, out status, IntPtr.Zero, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN_IF,
                                  FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT, IntPtr.Zero, 0);
        if (result < 0) {
          if (handle != null) handle.Dispose();
          throw Fail("opening " + name, RtlNtStatusToDosError(result));
        }
        return handle;
      } finally {
        if (added) folder.DangerousRelease();
        Marshal.FreeHGlobal(security);
        Marshal.FreeHGlobal(unicode);
        Marshal.FreeHGlobal(text);
      }
    }

    // The descriptor's list on an open entry, protected (SetSecurityInfo on the handle, the owner
    // left as it is).
    static void SetProtectedList(SafeFileHandle handle, byte[] descriptor, string label) {
      RawAcl acl = new RawSecurityDescriptor(descriptor, 0).DiscretionaryAcl;
      if (acl == null) throw new ArgumentException("the descriptor has no list");
      var bytes = new byte[acl.BinaryLength];
      acl.GetBinaryForm(bytes, 0);
      IntPtr list = Marshal.AllocHGlobal(bytes.Length);
      try {
        Marshal.Copy(bytes, 0, list, bytes.Length);
        uint result = SetSecurityInfo(handle, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                                      IntPtr.Zero, IntPtr.Zero, list, IntPtr.Zero);
        if (result != 0) throw Fail("setting the access list of " + label, (int)result);
      } finally {
        Marshal.FreeHGlobal(list);
      }
    }

    // The names in an open folder (not . and ..), read from its handle.
    public static List<string> List(SafeFileHandle folder) {
      var names = new List<string>();
      const int size = 64 * 1024;
      IntPtr buffer = Marshal.AllocHGlobal(size);
      try {
        int infoClass = FileFullDirectoryRestartInfo;
        while (true) {
          if (!GetFileInformationByHandleEx(folder, infoClass, buffer, size)) {
            int error = Marshal.GetLastWin32Error();
            if (error == ERROR_NO_MORE_FILES) break;
            throw Fail("listing a folder", error);
          }
          infoClass = FileFullDirectoryInfo;
          long offset = 0;
          while (true) {
            // FILE_FULL_DIR_INFO: NextEntryOffset at 0, FileNameLength at 60, FileName at 68
            IntPtr entry = new IntPtr(buffer.ToInt64() + offset);
            int next = Marshal.ReadInt32(entry, 0);
            int length = Marshal.ReadInt32(entry, 60);
            string name = Marshal.PtrToStringUni(new IntPtr(entry.ToInt64() + 68), length / 2);
            if (name != "." && name != "..") names.Add(name);
            if (next == 0) break;
            offset += next;
          }
        }
      } finally {
        Marshal.FreeHGlobal(buffer);
      }
      return names;
    }

    // Removes the entry `name` of an open folder by its own handle. Returns null when it isn't
    // there, "removed" (a folder: emptied the same way first), "removed the link itself" (a link
    // is never followed), or "kept: <why>" when the rules keep it. Errors throw; part of a folder
    // may be gone then.
    public static string RemoveIn(SafeFileHandle folder, string name, int rules) {
      using (SafeFileHandle handle = OpenIn(folder, name, DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | FILE_LIST_DIRECTORY)) {
        if (handle == null) return null;
        uint attributes = Attributes(handle);
        bool link = (attributes & ATTR_REPARSE_POINT) != 0, isFolder = (attributes & ATTR_DIRECTORY) != 0;
        if ((rules & PlainFilesOnly) != 0 && (link || isFolder)) return "kept: not a plain file";
        if ((rules & PlainFilesOnly) != 0 && LinkCount(handle) > 1) return "kept: a file with more than one name (a hard link)";
        if (link) {
          if ((rules & RefuseLinks) != 0) throw new IOException(name + " is a link: nothing was removed");
          DeleteByHandle(handle, name);
          return "removed the link itself";
        }
        bool ours = OwnedByAdministrators(handle);
        if (isFolder && !ours) return "kept: a folder owned by " + Owner(handle) + ", not SYSTEM or Administrators";
        if (!ours && (rules & (PlainFilesOnly | AdminOwnedOnly)) != 0) return "kept: owned by " + Owner(handle) + ", not SYSTEM or Administrators";
        if (!isFolder && (rules & RefuseLinks) != 0 && LinkCount(handle) > 1) throw new IOException(name + " has more than one name (a hard link): nothing was removed");
        if (isFolder) {
          if ((rules & RefuseLinks) != 0) {
            string found = FindLinkOrStranger(handle, name, (rules & AdminOwnedOnly) != 0);
            if (found != null) throw new IOException(found + ": nothing was removed");
          }
          Empty(handle, name, rules);
        }
        DeleteByHandle(handle, name);
        return "removed";
      }
    }

    // Removes the folder `name` of an open folder when it is empty, not a link, and owned by
    // SYSTEM or Administrators; true when it went.
    public static bool RemoveIfEmpty(SafeFileHandle folder, string name) {
      using (SafeFileHandle handle = OpenIn(folder, name, DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)) {
        if (handle == null) return false;
        uint attributes = Attributes(handle);
        if ((attributes & (ATTR_REPARSE_POINT | ATTR_DIRECTORY)) != ATTR_DIRECTORY || !OwnedByAdministrators(handle)) return false;
        if (List(handle).Count > 0) return false;
        try {
          DeleteByHandle(handle, name);
          return true;
        } catch (IOException) {
          return false;
        }
      }
    }

    // The first link, file with more than one name, or (when adminOwned) entry not owned by
    // SYSTEM or Administrators below an open folder, never entering a link; null when none.
    public static string FindLinkOrStranger(SafeFileHandle folder, string label, bool adminOwned) {
      foreach (string name in List(folder)) {
        string at = label + "\\" + name;
        using (SafeFileHandle handle = OpenIn(folder, name, READ_CONTROL | FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)) {
          if (handle == null) continue;
          uint attributes = Attributes(handle);
          if ((attributes & ATTR_REPARSE_POINT) != 0) return at + " is a link";
          if (adminOwned && !OwnedByAdministrators(handle)) return at + " is owned by " + Owner(handle) + ", not SYSTEM or Administrators";
          if ((attributes & ATTR_DIRECTORY) != 0) {
            string found = FindLinkOrStranger(handle, at, adminOwned);
            if (found != null) return found;
          } else if (LinkCount(handle) > 1) {
            return at + " has more than one name (a hard link)";
          }
        }
      }
      return null;
    }

    // The first link or file with more than one name at or below the folder a path names (the
    // folder itself must be no link); null when none.
    public static string FindLink(string path) {
      using (SafeFileHandle handle = OpenFolder(path)) {
        if (handle == null) return null;
        return FindLinkOrStranger(handle, Full(path), false);
      }
    }

    // The folder a path names: owned by SYSTEM or Administrators, and so is everything in it?
    public static string FindStranger(string path) {
      using (SafeFileHandle handle = OpenFolder(path)) {
        if (handle == null) return null;
        if (!OwnedByAdministrators(handle)) return Full(path) + " is owned by " + Owner(handle) + ", not SYSTEM or Administrators";
        return FindLinkOrStranger(handle, Full(path), true);
      }
    }

    // A plain file (no folder, no link, one name) in an open folder, owned by SYSTEM or
    // Administrators, opened for reading and held so nobody can replace, rename or change it
    // while it is open (share: read only); null when it isn't there or isn't such a file.
    public static SafeFileHandle OpenAdminOwnedFile(SafeFileHandle folder, string name) {
      SafeFileHandle handle = OpenIn(folder, name, FILE_READ_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL, FILE_SHARE_READ, 0);
      if (handle == null) return null;
      try {
        uint attributes = Attributes(handle);
        if ((attributes & (ATTR_REPARSE_POINT | ATTR_DIRECTORY)) == 0 && LinkCount(handle) == 1 && OwnedByAdministrators(handle)) {
          return handle;
        }
      } catch {
        handle.Dispose();
        throw;
      }
      handle.Dispose();
      return null;
    }

    // config\'s access lists, set through handles (consolidation plan section 5): config\ itself
    // protected, SYSTEM and Administrators full control and Users read; credentials\ protected,
    // SYSTEM and Administrators only, and set first, so its files are never readable by more;
    // every other entry inherits (the inherited entries written as Windows would compute them,
    // nothing explicit). Administrators own all of it. The tree is looked at first, and any link or
    // file with more than one name refuses it before anything changes; each entry is then checked
    // again through the handle its owner and list are set on, and a folder's own list is set
    // before it is listed, so nothing planted meanwhile is followed or changed.
    public static void SecureConfig(string path) {
      bool was;
      RtlAdjustPrivilege(SE_RESTORE_PRIVILEGE, true, false, out was);
      RtlAdjustPrivilege(SE_TAKE_OWNERSHIP_PRIVILEGE, true, false, out was);
      RtlAdjustPrivilege(SE_BACKUP_PRIVILEGE, true, false, out was);
      string full = Full(path);
      using (SafeFileHandle config = OpenFolderFor(full, READ_CONTROL | WRITE_DAC | WRITE_OWNER)) {
        if (config == null) throw new IOException(full + " isn't there");
        string found = FindLinkOrStranger(config, full, false);
        if (found != null) throw new IOException(found + ": the access lists were not changed");
        var admins = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        var system = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
        var users = new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null);
        var closed = new[] { new KeyValuePair<SecurityIdentifier, int>(system, FullControl), new KeyValuePair<SecurityIdentifier, int>(admins, FullControl) };
        var open = new[] { closed[0], closed[1], new KeyValuePair<SecurityIdentifier, int>(users, ReadAndExecute) };
        using (SafeFileHandle credentials = OpenIn(config, "credentials", SecureAccess, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN_FOR_BACKUP_INTENT)) {
          if (credentials != null) {
            CheckEntry(credentials, full + "\\credentials");
            if ((Attributes(credentials) & ATTR_DIRECTORY) == 0) throw new IOException(full + "\\credentials isn't a folder");
            SetList(credentials, admins, closed, true, true);
            SecureChildren(credentials, full + "\\credentials", admins, closed, null);
          }
        }
        SetList(config, admins, open, true, true);
        SecureChildren(config, full, admins, open, "credentials");
      }
    }

    const uint SecureAccess = READ_CONTROL | WRITE_DAC | WRITE_OWNER | FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY;

    static SafeFileHandle OpenFolderFor(string full, uint extra) {
      SafeFileHandle check = OpenFolder(full);  // not a link, and where the path says
      if (check == null) return null;
      check.Dispose();
      SafeFileHandle handle = CreateFileW(full, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE | extra,
                                          FILE_SHARE_READ | FILE_SHARE_WRITE, IntPtr.Zero, OPEN_EXISTING,
                                          FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, IntPtr.Zero);
      if (handle.IsInvalid) {
        int error = Marshal.GetLastWin32Error();
        handle.Dispose();
        throw Fail("opening " + full, error);
      }
      try {
        if ((Attributes(handle) & (ATTR_REPARSE_POINT | ATTR_DIRECTORY)) != ATTR_DIRECTORY) throw new IOException(full + " changed while it was opened");
        if (!string.Equals(FinalPath(handle), full, StringComparison.OrdinalIgnoreCase)) throw new IOException(full + " moved while it was opened");
        return handle;
      } catch {
        handle.Dispose();
        throw;
      }
    }

    static void CheckEntry(SafeFileHandle handle, string label) {
      uint attributes = Attributes(handle);
      if ((attributes & ATTR_REPARSE_POINT) != 0) throw new IOException(label + " is a link: stopped there");
      if ((attributes & ATTR_DIRECTORY) == 0 && LinkCount(handle) > 1) throw new IOException(label + " has more than one name (a hard link): stopped there");
    }

    // Each entry below an open folder whose own list is set: checked, its owner and inherited list
    // set through its handle, a folder before it is listed. `skip`: a name left alone (credentials).
    static void SecureChildren(SafeFileHandle folder, string label, SecurityIdentifier owner,
                               KeyValuePair<SecurityIdentifier, int>[] inheritable, string skip) {
      foreach (string name in List(folder)) {
        if (skip != null && string.Equals(name, skip, StringComparison.OrdinalIgnoreCase)) continue;
        string at = label + "\\" + name;
        using (SafeFileHandle handle = OpenIn(folder, name, SecureAccess, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN_FOR_BACKUP_INTENT)) {
          if (handle == null) continue;
          CheckEntry(handle, at);
          bool isFolder = (Attributes(handle) & ATTR_DIRECTORY) != 0;
          SetList(handle, owner, inheritable, false, isFolder);
          if (isFolder) SecureChildren(handle, at, owner, inheritable, null);
        }
      }
    }

    // Owner and list through the handle, as they are (NtSetSecurityObject, no propagation and no
    // look at the parent): protected with the entries inheritable (a list's own top), or the
    // entries marked inherited, as a child of that top gets them.
    static void SetList(SafeFileHandle handle, SecurityIdentifier owner, KeyValuePair<SecurityIdentifier, int>[] entries,
                        bool top, bool isFolder) {
      var acl = new RawAcl(GenericAcl.AclRevision, entries.Length);
      AceFlags flags = top ? AceFlags.ObjectInherit | AceFlags.ContainerInherit
                           : (isFolder ? AceFlags.ObjectInherit | AceFlags.ContainerInherit | AceFlags.Inherited : AceFlags.Inherited);
      for (int i = 0; i < entries.Length; i++) {
        acl.InsertAce(i, new CommonAce(flags, AceQualifier.AccessAllowed, entries[i].Value, entries[i].Key, false, null));
      }
      ControlFlags control = ControlFlags.DiscretionaryAclPresent | ControlFlags.SelfRelative
                             | (top ? ControlFlags.DiscretionaryAclProtected : ControlFlags.DiscretionaryAclAutoInherited);
      var descriptor = new RawSecurityDescriptor(control, owner, null, null, acl);
      var bytes = new byte[descriptor.BinaryLength];
      descriptor.GetBinaryForm(bytes, 0);
      uint info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION
                  | (top ? PROTECTED_DACL_SECURITY_INFORMATION : UNPROTECTED_DACL_SECURITY_INFORMATION);
      if (!SetKernelObjectSecurity(handle, info, bytes)) throw Fail("setting an access list", Marshal.GetLastWin32Error());
    }

    // Renames the folder `from` names to `name` in the folder `toParent` names, on the handle that
    // was checked: `from` is opened once without following it (and must be where its path says),
    // held without FILE_SHARE_DELETE so nobody renames it meanwhile, looked at for links (a link or
    // a file with more than one name anywhere in it refuses the move), and that same handle is
    // renamed (FileRenameInfo, the new parent by its handle). A folder swapped in on the way after
    // the look is never the one moved. Never replaces. Errors keep their Win32 code in HResult
    // (ERROR_NOT_SAME_DEVICE: another volume, copy instead).
    public static void MoveFolder(string from, string toParent, string name) {
      if (string.IsNullOrEmpty(name) || name.IndexOfAny(new[] { '\\', '/', ':', '*', '?' }) >= 0) throw new ArgumentException("not a single name: " + name);
      string full = Full(from);
      using (SafeFileHandle source = OpenFolderFor(full, DELETE | READ_CONTROL)) {
        if (source == null) throw new IOException(full + " isn't there");
        string found = FindLinkOrStranger(source, full, false);
        if (found != null) throw new IOException(found + ": nothing was moved");
        using (SafeFileHandle parent = OpenFolder(toParent)) {
          if (parent == null) throw new IOException(Full(toParent) + " isn't there");
          RenameInto(source, parent, name, "moving " + full + " to " + Full(toParent) + "\\" + name);
        }
      }
    }

    // Moves the entry `name` of the open folder `from` into the open folder `to` under the same
    // name, through the entry's own handle (track W2: pyrovision-app.ps1's crash-recovery files
    // as SYSTEM). Only a plain file (no folder, no link), with one name, that SYSTEM or
    // Administrators own; held read-shared only while it is looked at and renamed, so it can't be
    // changed or swapped meanwhile. Never replaces. Returns null when it isn't there, "moved", or
    // "kept: <why>". Errors throw, keeping their Win32 code in HResult.
    public static string MoveFileIn(SafeFileHandle from, string name, SafeFileHandle to) {
      if (to == null) throw new ArgumentNullException("to");
      using (SafeFileHandle handle = OpenIn(from, name, DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES, FILE_SHARE_READ, 0)) {
        if (handle == null) return null;
        uint attributes = Attributes(handle);
        if ((attributes & (ATTR_REPARSE_POINT | ATTR_DIRECTORY)) != 0) return "kept: not a plain file";
        if (LinkCount(handle) > 1) return "kept: a file with more than one name (a hard link)";
        if (!OwnedByAdministrators(handle)) return "kept: owned by " + Owner(handle) + ", not SYSTEM or Administrators";
        RenameInto(handle, to, name, "moving " + name);
        return "moved";
      }
    }

    // Renames the open entry `source` to `name` in the open folder `parent` (FileRenameInformation
    // with the new parent by its handle; NtSetInformationFile, as kernel32 refuses a
    // RootDirectory). Never replaces.
    static void RenameInto(SafeFileHandle source, SafeFileHandle parent, string name, string what) {
      if (string.IsNullOrEmpty(name) || name.IndexOfAny(new[] { '\\', '/', ':', '*', '?' }) >= 0) throw new ArgumentException("not a single name: " + name);
      // FILE_RENAME_INFO: Flags (4, padded to 8), RootDirectory (8), FileNameLength (4), FileName
      byte[] text = Encoding.Unicode.GetBytes(name);
      int size = 20 + text.Length + 2;
      IntPtr buffer = Marshal.AllocHGlobal(size);
      bool added = false;
      try {
        for (int i = 0; i < size; i++) Marshal.WriteByte(buffer, i, 0);
        parent.DangerousAddRef(ref added);
        Marshal.WriteIntPtr(buffer, 8, parent.DangerousGetHandle());
        Marshal.WriteInt32(buffer, 16, text.Length);
        Marshal.Copy(text, 0, new IntPtr(buffer.ToInt64() + 20), text.Length);
        IO_STATUS_BLOCK status;
        int result = NtSetInformationFile(source, out status, buffer, (uint)size, 10);  // FileRenameInformation
        if (result != 0) {
          throw Fail(what, RtlNtStatusToDosError(result));
        }
      } finally {
        if (added) parent.DangerousRelease();
        Marshal.FreeHGlobal(buffer);
      }
    }

    // Copies the folder `from` names into the existing folder `to`, file by file through handles:
    // any link (or file with more than one name) in the source fails the copy, nothing is
    // overwritten, and each copied file is read back and compared (SHA-256) with the bytes read
    // from its source. Returns the number of files copied.
    public static int CopyTree(string from, string to) {
      using (SafeFileHandle handle = OpenFolder(from)) {
        if (handle == null) throw new IOException(Full(from) + " isn't there");
        return CopyFolder(handle, Full(from), Full(to));
      }
    }

    static int CopyFolder(SafeFileHandle source, string label, string to) {
      int copied = 0;
      foreach (string name in List(source)) {
        string at = label + "\\" + name;
        using (SafeFileHandle handle = OpenIn(source, name, FILE_READ_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL)) {
          if (handle == null) throw new IOException(at + " went away during the copy");
          uint attributes = Attributes(handle);
          if ((attributes & ATTR_REPARSE_POINT) != 0) throw new IOException(at + " is a link, which isn't copied");
          string target = Path.Combine(to, name);
          if ((attributes & ATTR_DIRECTORY) != 0) {
            Directory.CreateDirectory(target);
            copied += CopyFolder(handle, at, target);
          } else {
            if (LinkCount(handle) > 1) throw new IOException(at + " has more than one name (a hard link), which isn't copied");
            CopyFile(handle, at, target);
            copied++;
          }
        }
      }
      return copied;
    }

    static void CopyFile(SafeFileHandle source, string label, string target) {
      byte[] read, written;
      var buffer = new byte[81920];
      using (SHA256 sha = SHA256.Create())
      using (var input = new FileStream(source, FileAccess.Read, 4096, false))
      using (var output = new FileStream(target, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
        int count;
        while ((count = input.Read(buffer, 0, buffer.Length)) > 0) {
          sha.TransformBlock(buffer, 0, count, null, 0);
          output.Write(buffer, 0, count);
        }
        sha.TransformFinalBlock(buffer, 0, 0);
        read = sha.Hash;
      }
      using (SHA256 sha = SHA256.Create())
      using (var check = new FileStream(target, FileMode.Open, FileAccess.Read, FileShare.Read)) {
        written = sha.ComputeHash(check);
      }
      if (read.Length != written.Length) throw new IOException(label + " differs in the copy (SHA-256)");
      for (int i = 0; i < read.Length; i++) {
        if (read[i] != written[i]) throw new IOException(label + " differs in the copy (SHA-256)");
      }
    }

    static void Empty(SafeFileHandle folder, string label, int rules) {
      foreach (string name in List(folder)) {
        string result = RemoveIn(folder, name, rules);
        if (result != null && result.StartsWith("kept", StringComparison.Ordinal)) {
          throw new IOException(label + "\\" + name + " " + result + ", so " + label + " stays");
        }
      }
    }

    static SafeFileHandle OpenIn(SafeFileHandle folder, string name, uint access) {
      return OpenIn(folder, name, access, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    }

    static SafeFileHandle OpenIn(SafeFileHandle folder, string name, uint access, uint share, uint options) {
      if (string.IsNullOrEmpty(name) || name == "." || name == ".." || name.IndexOfAny(new[] { '\\', '/', ':', '*', '?' }) >= 0) {
        throw new ArgumentException("not a single name: " + name);
      }
      IntPtr text = Marshal.StringToHGlobalUni(name);
      IntPtr unicode = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(UNICODE_STRING)));
      bool added = false;
      try {
        var value = new UNICODE_STRING { Length = (ushort)(name.Length * 2), MaximumLength = (ushort)(name.Length * 2), Buffer = text };
        Marshal.StructureToPtr(value, unicode, false);
        folder.DangerousAddRef(ref added);
        var attributes = new OBJECT_ATTRIBUTES {
          Length = Marshal.SizeOf(typeof(OBJECT_ATTRIBUTES)), RootDirectory = folder.DangerousGetHandle(),
          ObjectName = unicode, Attributes = OBJ_CASE_INSENSITIVE
        };
        SafeFileHandle handle;
        IO_STATUS_BLOCK status;
        int result = NtCreateFile(out handle, access | SYNCHRONIZE, ref attributes, out status, IntPtr.Zero, 0,
                                  share, FILE_OPEN,
                                  FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT | options, IntPtr.Zero, 0);
        if (result < 0) {
          if (handle != null) handle.Dispose();
          if (result == STATUS_OBJECT_NAME_NOT_FOUND || result == STATUS_OBJECT_PATH_NOT_FOUND) return null;
          throw Fail("opening " + name, RtlNtStatusToDosError(result));
        }
        return handle;
      } finally {
        if (added) folder.DangerousRelease();
        Marshal.FreeHGlobal(unicode);
        Marshal.FreeHGlobal(text);
      }
    }

    static uint Attributes(SafeFileHandle handle) {
      IntPtr buffer = Marshal.AllocHGlobal(8);  // FILE_ATTRIBUTE_TAG_INFO
      try {
        if (!GetFileInformationByHandleEx(handle, FileAttributeTagInfo, buffer, 8)) throw Fail("reading attributes", Marshal.GetLastWin32Error());
        return (uint)Marshal.ReadInt32(buffer, 0);
      } finally {
        Marshal.FreeHGlobal(buffer);
      }
    }

    static uint LinkCount(SafeFileHandle handle) {
      IntPtr buffer = Marshal.AllocHGlobal(24);  // FILE_STANDARD_INFO: NumberOfLinks at 16
      try {
        if (!GetFileInformationByHandleEx(handle, FileStandardInfo, buffer, 24)) throw Fail("reading the link count", Marshal.GetLastWin32Error());
        return (uint)Marshal.ReadInt32(buffer, 16);
      } finally {
        Marshal.FreeHGlobal(buffer);
      }
    }

    static void SetAttributes(SafeFileHandle handle, uint attributes) {
      IntPtr buffer = Marshal.AllocHGlobal(40);  // FILE_BASIC_INFO: four times (0 = unchanged), FileAttributes at 32
      try {
        for (int i = 0; i < 40; i += 4) Marshal.WriteInt32(buffer, i, 0);
        Marshal.WriteInt32(buffer, 32, (int)(attributes == 0 ? ATTR_NORMAL : attributes));
        if (!SetFileInformationByHandle(handle, FileBasicInfo, buffer, 40)) throw Fail("clearing read-only", Marshal.GetLastWin32Error());
      } finally {
        Marshal.FreeHGlobal(buffer);
      }
    }

    static void DeleteByHandle(SafeFileHandle handle, string label) {
      IntPtr buffer = Marshal.AllocHGlobal(4);
      try {
        // FILE_DISPOSITION_FLAG_DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE: gone at once
        Marshal.WriteInt32(buffer, 0, 0x1 | 0x2 | 0x10);
        if (SetFileInformationByHandle(handle, FileDispositionInfoEx, buffer, 4)) return;
        int error = Marshal.GetLastWin32Error();
        if (error != ERROR_INVALID_PARAMETER && error != ERROR_INVALID_FUNCTION && error != ERROR_NOT_SUPPORTED) throw Fail("removing " + label, error);
        // Before Windows 10 1809, or a file system without it: read-only off, then the plain disposition
        uint attributes = Attributes(handle);
        if ((attributes & ATTR_READONLY) != 0) {
          // The attribute belongs to the file, not the name: never changed on one with other names
          if (LinkCount(handle) > 1) throw new IOException(label + " is read-only and has more than one name: kept");
          SetAttributes(handle, attributes & ~ATTR_READONLY);
        }
        Marshal.WriteInt32(buffer, 0, 1);  // FILE_DISPOSITION_INFO.DeleteFile
        if (!SetFileInformationByHandle(handle, FileDispositionInfo, buffer, 1)) throw Fail("removing " + label, Marshal.GetLastWin32Error());
      } finally {
        Marshal.FreeHGlobal(buffer);
      }
    }

    static SecurityIdentifier OwnerSid(SafeFileHandle handle) {
      IntPtr owner, descriptor;
      uint result = GetSecurityInfo(handle, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, out owner, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, out descriptor);
      if (result != 0) throw Fail("reading the owner", (int)result);
      try {
        return new SecurityIdentifier(owner);
      } finally {
        LocalFree(descriptor);
      }
    }

    static bool OwnedByAdministrators(SafeFileHandle handle) {
      SecurityIdentifier sid = OwnerSid(handle);
      return sid.IsWellKnown(WellKnownSidType.LocalSystemSid) || sid.IsWellKnown(WellKnownSidType.BuiltinAdministratorsSid);
    }

    static string Owner(SafeFileHandle handle) {
      return OwnerSid(handle).Value;
    }

    static string FinalPath(SafeFileHandle handle) {
      var path = new StringBuilder(1024);
      uint length = GetFinalPathNameByHandleW(handle, path, (uint)path.Capacity, 0);
      if (length >= path.Capacity) {
        path = new StringBuilder((int)length + 1);
        length = GetFinalPathNameByHandleW(handle, path, (uint)path.Capacity, 0);
      }
      if (length == 0) throw Fail("reading where a folder is", Marshal.GetLastWin32Error());
      string text = path.ToString();
      if (text.StartsWith(@"\\?\UNC\", StringComparison.Ordinal)) return @"\\" + text.Substring(8).TrimEnd('\\');
      if (text.StartsWith(@"\\?\", StringComparison.Ordinal)) return text.Substring(4).TrimEnd('\\');
      return text.TrimEnd('\\');
    }
  }
}
