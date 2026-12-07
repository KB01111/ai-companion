//! Windows taskbar jump list: right-click tasks that relaunch the single-instance exe
//! with the arguments the launch-activation layer routes to navigation. Every step is
//! fail-soft; a missing jump list never affects startup.

#[cfg(windows)]
mod native {
    use std::os::windows::ffi::OsStrExt;

    use windows::{
        core::{IUnknown, Interface, GUID, HRESULT, PCWSTR},
        Win32::{
            Foundation::PROPERTYKEY,
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            UI::{
                Shell::{
                    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
                    PropertiesSystem::IPropertyStore, ShellLink,
                },
                WindowsAndMessaging::SW_SHOWNORMAL,
            },
        },
    };

    /// Taskbar tasks, mirroring the tray menu's destinations: launch the exe with exactly
    /// the arguments the activation contract routes.
    const TASKS: [(&str, &str); 3] = [
        ("New conversation", "--new-conversation"),
        ("Open companion window", "--companion"),
        ("Settings", "--settings"),
    ];

    /// `System.Title` (PKEY_Title): the property the taskbar reads for a task's label.
    /// Declared here because the windows crate's constant sits behind a feature this
    /// app's dependency set does not enable.
    const PKEY_TITLE: PROPERTYKEY =
        PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };

    /// The first three vtable slots of every COM interface.
    #[repr(C)]
    struct UnknownSlots {
        _query_interface: unsafe extern "system" fn(
            this: *mut core::ffi::c_void,
            iid: *const GUID,
            out: *mut *mut core::ffi::c_void,
        ) -> HRESULT,
        _add_ref: unsafe extern "system" fn(this: *mut core::ffi::c_void) -> u32,
        _release: unsafe extern "system" fn(this: *mut core::ffi::c_void) -> u32,
    }

    /// `ICustomDestinationList` slots through `AddUserTasks` (slot 7). The windows crate
    /// gates the task-array methods behind its `Win32_UI_Shell_Common` feature, which this
    /// app cannot enable without a dependency change; the layout is the shell's frozen
    /// ABI and the earlier slots exist here only to preserve offsets.
    #[repr(C)]
    struct TasksSlots {
        _unknown: UnknownSlots,
        _set_app_id: usize,
        _begin_list: usize,
        _append_category: usize,
        _append_known_category: usize,
        add_user_tasks:
            unsafe extern "system" fn(this: *mut core::ffi::c_void, tasks: *mut core::ffi::c_void) -> HRESULT,
    }

    /// `IObjectCollection` slots through `AddObject` (slot 5); same feature situation as
    /// `TasksSlots`.
    #[repr(C)]
    struct CollectionSlots {
        _unknown: UnknownSlots,
        _get_count: usize,
        _get_at: usize,
        add_object: unsafe extern "system" fn(this: *mut core::ffi::c_void, task: *mut core::ffi::c_void) -> HRESULT,
    }

    pub fn install(app_id: &str) {
        let Ok(exe) = std::env::current_exe() else {
            tracing::warn!("jump list skipped: the executable path is unavailable");
            return;
        };
        // Shell COM prefers its own apartment; the setup thread already belongs to
        // WebView2's. The work is small and every failure only costs the tasks list.
        let app_id = app_id.to_owned();
        let spawned = std::thread::Builder::new().name("helios-jumplist".into()).spawn(move || {
            if let Err(error) = install_tasks(&exe, &app_id) {
                tracing::warn!("jump list not installed: {error}");
            }
        });
        if spawned.is_err() {
            tracing::warn!("jump list skipped: the installer thread could not start");
        }
    }

    fn install_tasks(exe: &std::path::Path, app_id: &str) -> windows::core::Result<()> {
        // SAFETY: runs on a dedicated STA thread with COM initialized via `CoInitializeEx` and paired with `Com::drop`.
        unsafe {
            // SAFETY: this dedicated thread has no prior COM apartment to conflict with;
            // every COM pointer below is released before CoUninitialize.
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            struct Com;
            impl Drop for Com {
                fn drop(&mut self) {
                    // SAFETY: pairs with the successful CoInitializeEx in this thread.
                    unsafe { CoUninitialize() }
                }
            }
            let _com = Com;

            // SAFETY: the destination-list object is created in this apartment and released by its wrapper.
            let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
            // The removed-destinations array is not inspected; dropping it releases it.
            // The installer stamps the Start-menu and desktop shortcuts with the bundle identifier
            // as their AppUserModelID; the list must carry the same one or the taskbar attaches
            // the tasks to a different, anonymous group.
            let app_id = wide(app_id);
            list.SetAppID(PCWSTR(app_id.as_ptr()))?;
            let mut slots = 0u32;
            let _removed: IUnknown = list.BeginList(&mut slots)?;

            // SAFETY: CLSID_EnumerableObjectCollection asked as IUnknown: every COM object
            // answers to it, and the wrapper releases the collection on drop.
            let collection: IUnknown = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
            // SAFETY: a COM interface's first field is its vtable pointer; the collection
            // is alive for the whole scope.
            let collection_vtable = *(Interface::as_raw(&collection) as *const *const CollectionSlots);
            for (title, args) in TASKS {
                let link = shell_link(exe, title, args)?;
                // SAFETY: AddObject is vtable slot 5 of IObjectCollection; `link` is a live
                // IShellLinkW, passed as its IUnknown base.
                ((*collection_vtable).add_object)(Interface::as_raw(&collection), Interface::as_raw(&link)).ok()?;
            }
            // SAFETY: AddUserTasks is vtable slot 7 of ICustomDestinationList; the list
            // and the collection pointer are still live.
            let list_vtable = *(Interface::as_raw(&list) as *const *const TasksSlots);
            ((*list_vtable).add_user_tasks)(Interface::as_raw(&list), Interface::as_raw(&collection)).ok()?;
            list.CommitList()?;
            Ok(())
        }
    }

    // SAFETY: caller must invoke inside an initialized COM apartment.
    unsafe fn shell_link(exe: &std::path::Path, title: &str, args: &str) -> windows::core::Result<IShellLinkW> {
        // SAFETY: all COM pointers and NUL-terminated UTF-16 buffers stay live for each call inside the caller's COM apartment.
        unsafe {
            // SAFETY: CoCreateInstance in this thread's initialized apartment.
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let mut path: Vec<u16> = exe.as_os_str().encode_wide().collect();
            path.push(0);
            // SAFETY: the UTF-16 buffers are NUL terminated and live for each call.
            link.SetPath(PCWSTR(path.as_ptr()))?;
            let arguments = wide(args);
            link.SetArguments(PCWSTR(arguments.as_ptr()))?;
            // The description backs tools that read the shortcut without property support.
            let description = wide(title);
            link.SetDescription(PCWSTR(description.as_ptr()))?;
            // SAFETY: showing the relaunched window is a plain integer command.
            link.SetShowCmd(SW_SHOWNORMAL)?;
            // SAFETY: QueryInterface for IPropertyStore on a live IShellLinkW.
            let store: IPropertyStore = link.cast()?;
            // SAFETY: the PROPVARIANT owns its BSTR copy and releases it on drop.
            let label = PROPVARIANT::from(title);
            store.SetValue(&PKEY_TITLE, &label)?;
            let _ = store.Commit();
            Ok(link)
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn tasks_relaunch_the_exe_with_the_routed_activation_arguments() {
            assert_eq!(
                TASKS,
                [
                    ("New conversation", "--new-conversation"),
                    ("Open companion window", "--companion"),
                    ("Settings", "--settings"),
                ]
            );
            assert!(TASKS.iter().all(|(title, args)| !title.is_empty() && args.starts_with("--")));
        }

        #[test]
        fn the_mirrored_vtables_reach_the_documented_slots() {
            // AddUserTasks is slot 7 of ICustomDestinationList; AddObject is slot 5 of
            // IObjectCollection, counting three IUnknown slots plus own methods.
            assert_eq!(std::mem::size_of::<UnknownSlots>(), 3 * std::mem::size_of::<usize>());
            assert_eq!(std::mem::offset_of!(TasksSlots, add_user_tasks), 7 * std::mem::size_of::<usize>());
            assert_eq!(std::mem::offset_of!(CollectionSlots, add_object), 5 * std::mem::size_of::<usize>());
        }
    }
}

#[cfg(windows)]
pub use native::install;
#[cfg(not(windows))]
pub fn install(app_id: &str) {}
