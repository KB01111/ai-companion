"""CPython 3.13.17 IOCP loop with an unnamed Windows event for host wakeups.

The stock proactor wakes through TCP socketpair(), which requires networking.
This pinned adapter keeps CPython's IOCP transports and wait cancellation. The
kernel has no interactive console: cancellation arrives on the host protocol,
and the owning Windows Job supplies unconditional process-tree termination.
"""
import asyncio
from asyncio import base_events, windows_events
import _overlapped
import _winapi
import sys
import threading


class MxcProactorEventLoop(windows_events.ProactorEventLoop):
    def __init__(self):
        if sys.version_info[:3] != (3, 13, 17):
            raise RuntimeError("The contained IOCP adapter requires CPython 3.13.17")
        # Pinned equivalent of BaseProactorEventLoop.__init__, without a TCP
        # self-pipe or console signal wakeup fd. No named IPC object is created.
        base_events.BaseEventLoop.__init__(self)
        self._proactor = windows_events.IocpProactor()
        self._selector = self._proactor
        self._self_reading_future = None
        self._accept_futures = {}
        self._proactor.set_loop(self)
        self._wakeup_lock = threading.RLock()
        self._wakeup_event = _overlapped.CreateEvent(None, True, False, None)

    def _write_to_self(self):
        # Also protects against concurrent teardown and handle reuse.
        with self._wakeup_lock:
            if self._wakeup_event is not None:
                _overlapped.SetEvent(self._wakeup_event)

    def _loop_self_reading(self, future=None):
        if self._self_reading_future is not future:
            return
        if future is not None:
            try:
                future.result()
            except asyncio.CancelledError:
                return
        with self._wakeup_lock:
            if self._wakeup_event is None:
                return
            # Calls queued before this reset are already in _ready; calls
            # after it set the event again, including before wait registration.
            _overlapped.ResetEvent(self._wakeup_event)
            future = self._proactor.wait_for_handle(self._wakeup_event)
            self._self_reading_future = future
        future.add_done_callback(self._loop_self_reading)

    def _cancel_wakeup_wait(self):
        if self._self_reading_future is not None:
            # _WaitHandleFuture owns unregister completion. Unlike socket IO,
            # its Overlapped isn't a pending read and must not be unregistered
            # early by ProactorEventLoop._run_forever_cleanup.
            self._self_reading_future.cancel()
            self._self_reading_future = None

    def _run_forever_cleanup(self):
        base_events.BaseEventLoop._run_forever_cleanup(self)
        self._cancel_wakeup_wait()

    def close(self):
        if self.is_running():
            raise RuntimeError("Cannot close a running event loop")
        if self.is_closed():
            return
        self._stop_accept_futures()
        with self._wakeup_lock:
            event, self._wakeup_event = self._wakeup_event, None
        self._cancel_wakeup_wait()
        # Drain cancelled registrations before closing their target handle.
        self._proactor.close()
        if event is not None:
            _winapi.CloseHandle(event)
        self._proactor = self._selector = None
        base_events.BaseEventLoop.close(self)


class MxcEventLoopPolicy(asyncio.WindowsProactorEventLoopPolicy):
    _loop_factory = MxcProactorEventLoop
