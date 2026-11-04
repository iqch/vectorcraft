"""Python facade installed into the in-process vectorcraft module by the host."""
import json as _json
import sys as _sys

_qt_app = None
_async_loop = None
_requests = {}
_tasks = set()
_callbacks = []
_subscriptions = {}
_subscription_id = 0
_dispatching_events = False
_unchanged = object()


def _selectors(value):
	if value is None:
		return None
	if isinstance(value, (str, int)):
		value = [value]
	value = tuple(value)
	if len(value) > 4096 or any(isinstance(v, bool) or not isinstance(v, (str, int)) or (isinstance(v, int) and (v <= 0 or v >= 2**64)) or (isinstance(v, str) and (not v or len(v) > 1024)) for v in value):
		raise ValueError("Use at most 4096 positive object ids or nonempty exact names")
	return value
	return


def _event_types(value):
	value = (value,) if isinstance(value, str) else tuple(value)
	if not value or any(v not in ("created", "changed", "deleted") for v in value):
		raise ValueError("events must contain created, changed and/or deleted")
	return value
	return


def subscribe(callback, objects=None, *, exclude=(), events=("created", "changed", "deleted"), document_id=None, pause_on_error=True):
	"""Observe this document. objects=None means all; names are exact, ids are integers."""
	global _subscription_id
	import inspect
	if not callable(callback) or inspect.iscoroutinefunction(callback):
		raise TypeError("Use a synchronous callback(event)")
	if len(_subscriptions) >= 512:
		raise RuntimeError("Too many event subscriptions")
	objects, exclude, events = _selectors(objects), _selectors(exclude) or (), _event_types(events)
	document_id, sequence = _watch(document_id)
	_subscription_id += 1
	subscription = Subscription(_subscription_id, document_id, sequence, callback, objects, exclude, events, pause_on_error)
	_subscriptions[subscription.id] = subscription
	return subscription
	return


def unsubscribe(subscription):
	"""Remove a Subscription or its integer id; safe to call repeatedly."""
	key = subscription.id if isinstance(subscription, Subscription) else subscription
	item = _subscriptions.pop(key, None)
	if item is not None:
		item.closed = True
		item.enabled = False
		if not any(s.document_id == item.document_id for s in _subscriptions.values()):
			_unwatch(item.document_id)
	return item is not None
	return


def subscriptions():
	return list(_subscriptions.values())
	return


class Subscription:
	def __init__(self, key, document_id, sequence, callback, objects, exclude, events, pause_on_error):
		self.id, self.document_id, self._sequence = key, document_id, sequence
		self.callback, self.objects, self.exclude, self.events = callback, objects, exclude, events
		self.enabled, self.closed, self.pause_on_error = True, False, pause_on_error
		self.last_error = None
		return


	def unsubscribe(self):
		return unsubscribe(self)
		return


	def pause(self):
		self.enabled = False
		return


	def resume(self):
		if self.closed:
			raise RuntimeError("Subscription is closed")
		_, self._sequence = _watch(self.document_id)
		self.enabled, self.last_error = True, None
		return


	def update(self, *, objects=_unchanged, exclude=_unchanged, events=_unchanged):
		"""Change filters from this point onward, without replaying queued events."""
		objects = self.objects if objects is _unchanged else _selectors(objects)
		exclude = self.exclude if exclude is _unchanged else _selectors(exclude) or ()
		events = self.events if events is _unchanged else _event_types(events)
		if self.closed:
			raise RuntimeError("Subscription is closed")
		_, self._sequence = _watch(self.document_id)
		self.objects, self.exclude, self.events = objects, exclude, events
		return


	def __enter__(self):
		return self
		return


	def __exit__(self, *error):
		self.unsubscribe()
		return


def _matches(selectors, change):
	return selectors is None or change["id"] in selectors or any(state.get("name") in selectors for state in (change.get("before"), change.get("after")) if state is not None)
	return


def _dispatch_events():
	global _dispatching_events
	if _dispatching_events:
		return False
	_dispatching_events = True
	try:
		result = _json.loads(_events_json())
		for event in result["events"]:
			for item in list(_subscriptions.values()):
				if item.closed or not item.enabled or item.id in event.get("origin", ()):
					continue
				if event["type"] != "resync" and (item.document_id != event["documentId"] or event["sequence"] <= item._sequence):
					continue
				payload = dict(event)
				if event["type"] == "objectsChanged":
					included = None if item.objects is None else frozenset(item.objects)
					excluded = frozenset(item.exclude)
					payload["changes"] = [c for c in event["changes"] if c["type"] in item.events and _matches(included, c) and not _matches(excluded, c)]
					if not payload["changes"] and not event["truncated"]:
						continue
				payload["subscriptionId"] = item.id
				try:
					_event_origin(event.get("origin", []) + [item.id])
					value = item.callback(_json.loads(_json.dumps(payload)))
					import inspect
					if inspect.isawaitable(value):
						if inspect.iscoroutine(value):
							value.close()
						raise TypeError("Event callbacks must complete synchronously")
				except Exception:
					import traceback
					item.last_error = traceback.format_exc()
					if item.pause_on_error:
						item.pause()
					log(f"Subscription {item.id}: {item.last_error}")
				finally:
					_event_origin([])
			if event["type"] == "documentClosed":
				for item in list(_subscriptions.values()):
					if item.document_id == event["documentId"]:
						unsubscribe(item)
		return result["pending"]
	finally:
		_dispatching_events = False
	return


def _loop():
	global _async_loop
	if _async_loop is None:
		import asyncio
		_async_loop = asyncio.new_event_loop()
	return _async_loop
	return


def execute_async(command, params=None):
	"""Queue a host command; await the returned Future without blocking the UI."""
	future = _loop().create_future()
	ticket = _submit(command, _json.dumps(params or {}, allow_nan=False))
	_requests[ticket] = future
	future.add_done_callback(lambda done: _cancel_future(ticket, done))
	return future
	return


def _cancel_future(ticket, future):
	if future.cancelled():
		_requests.pop(ticket, None)
		_cancel_request(ticket)
	return


def execute(command, params=None):
	"""Synchronous engine command in startup/menu/qt_callback callbacks."""
	return _json.loads(_execute(command, _json.dumps(params or {}, allow_nan=False)))
	return


def qt_callback(callback):
	"""Connect a normal synchronous Python handler to a Qt signal safely."""
	def queued(*args, **kwargs):
		if len(_callbacks) >= 512:
			raise RuntimeError("Qt callback queue is full")
		_callbacks.append((callback, args, kwargs))
		return
	return queued
	return


def _complete(ticket, value, error):
	future = _requests.pop(ticket, None)
	if future is not None and not future.done():
		if error:
			future.set_exception(RuntimeError(error))
		else:
			future.set_result(_json.loads(value))
	return


def _request_active(ticket):
	future = _requests.get(ticket)
	return future is not None and not future.done()
	return


def run(coroutine):
	"""Start an async script on the host UI loop; returns a cancellable Task."""
	task = _loop().create_task(coroutine)
	_tasks.add(task)
	task.add_done_callback(_task_done)
	return task
	return


def _task_done(task):
	_tasks.discard(task)
	if not task.cancelled() and task.exception() is not None:
		import traceback
		log(''.join(traceback.format_exception(task.exception())))
	return


def _schedule_callback(value):
	import inspect
	if inspect.iscoroutine(value):
		run(value)
	return


async def rasterize_region_async(name="AREA", width=1024, height=1024, exclude=False):
	"""Exact dimensions, independent X/Y scale, transparent RGBA8 PNG bytes."""
	import base64
	result = await execute_async("document.rasterRegion", {"name": name, "width": width, "height": height, "exclude": exclude})
	return base64.b64decode(result["dataBase64"])
	return


async def replace_raster_async(object_id, png_bytes):
	import base64
	return await execute_async("image.replaceBytes", {"id": object_id, "dataBase64": base64.b64encode(bytes(png_bytes)).decode("ascii")})
	return


async def get_metadata_async():
	return await execute_async("document.userMetadata")
	return


async def set_metadata_async(value):
	return await execute_async("document.userMetadata", {"value": value})
	return


def rasterize_region(name="AREA", width=1024, height=1024, exclude=False):
	import base64
	result = execute("document.rasterRegion", {"name": name, "width": width, "height": height, "exclude": exclude})
	return base64.b64decode(result["dataBase64"])
	return


def replace_raster(object_id, png_bytes):
	import base64
	return execute("image.replaceBytes", {"id": object_id, "dataBase64": base64.b64encode(bytes(png_bytes)).decode("ascii")})
	return


def get_metadata():
	return execute("document.userMetadata")
	return


def set_metadata(value):
	return execute("document.userMetadata", {"value": value})
	return


def update_metadata(values):
	data = get_metadata()
	data.update(values)
	return set_metadata(data)
	return


def run_steps(name, steps, reset=False):
	"""Run named synchronous steps; resume after the last completed checkpoint."""
	steps = list(steps)
	labels = [label for label, callback in steps]
	if len(set(labels)) != len(labels):
		raise ValueError("Step names must be unique")
	data = get_metadata()
	checkpoints = data.setdefault("_scriptCheckpoints", {})
	state = checkpoints.get(name, {}) if not reset else {}
	if state and state.get("steps") != labels:
		raise ValueError("Step list changed; use reset=True for a new run")
	state = {"steps": labels, "completed": state.get("completed", 0), "status": "running"}
	checkpoints[name] = state
	set_metadata(data)
	for index in range(state["completed"], len(steps)):
		try:
			steps[index][1]()
		except Exception as error:
			data = get_metadata()
			state.update(status="failed", error=str(error))
			data.setdefault("_scriptCheckpoints", {})[name] = state
			set_metadata(data)
			raise
		state.update(completed=index + 1, status="running")
		data = get_metadata()
		data.setdefault("_scriptCheckpoints", {})[name] = state
		set_metadata(data)
	state["status"] = "completed"
	data = get_metadata()
	data.setdefault("_scriptCheckpoints", {})[name] = state
	set_metadata(data)
	return state
	return


def qimage_to_png(image):
	from PySide6.QtCore import QBuffer, QIODevice
	from PySide6.QtGui import QImage
	if not isinstance(image, QImage) or image.isNull():
		raise ValueError("Expected a nonempty QImage")
	buffer = QBuffer()
	buffer.open(QIODevice.OpenModeFlag.WriteOnly)
	if not image.convertToFormat(QImage.Format.Format_RGBA8888).save(buffer, "PNG"):
		raise ValueError("Could not encode QImage as PNG")
	return bytes(buffer.data())
	return


def png_to_qimage(data):
	from PySide6.QtGui import QImage
	image = QImage.fromData(bytes(data), "PNG")
	if image.isNull():
		raise ValueError("Invalid PNG data")
	return image.convertToFormat(QImage.Format.Format_RGBA8888)
	return


def get_object_tree():
	"""Return a detached list of layer/object dictionaries for the active document."""
	return _json.loads(_object_tree_json())
	return


def get_document():
	"""Return the active document summary, including layers, selection and artboards."""
	return _json.loads(_document_json())
	return


def get_menus():
	return [Menu(path) for path in _json.loads(_menu_paths_json())]
	return


def find_menu(path):
	path = _path(path)
	return Menu(path) if path in _json.loads(_menu_paths_json()) else None
	return


def add_menu(path, before="Help"):
	path = _path(path)
	_register_menu(path, before)
	return Menu(path)
	return


def qt_application():
	"""Get/create the one QApplication; the host pumps it on the UI thread."""
	global _qt_app
	import os
	import PySide6
	from PySide6.QtCore import QCoreApplication
	from PySide6.QtWidgets import QApplication
	plugins = os.path.join(os.path.dirname(PySide6.__file__), "plugins")
	if os.path.isdir(plugins):
		QCoreApplication.addLibraryPath(plugins)
	_qt_app = QApplication.instance() or QApplication(["VectorCraft"])
	_qt_app.setQuitOnLastWindowClosed(False)
	return _qt_app
	return


def add_qmenu(menu, path=None, before="Help"):
	"""Attach a real QMenu, keeping its QAction icons, fonts and signals."""
	from PySide6.QtGui import QCursor
	qt_application()
	result = add_menu(path or menu.title(), before=before)
	_set_menu_callback(result.path, lambda: menu.popup(QCursor.pos()))
	return result
	return


def log(message):
	_log(str(message) + "\n")
	return


def show_log():
	_show_log()
	return


def _path(path):
	parts = path.split("/") if isinstance(path, str) else list(path)
	if not parts or any(not isinstance(part, str) or not part.strip() for part in parts):
		raise ValueError("A menu path must contain nonempty strings")
	return parts
	return


class Menu:
	def __init__(self, path):
		self.path = list(path)
		return


	def add_item(self, label, callback, *, icon="", bold=False, italic=False, color=None, enabled=True):
		"""icon: a glyph or local image path; color: an RGB tuple in 0..255."""
		if not callable(callback):
			raise TypeError("callback must be callable")
		return _add_item(self.path, label, callback, icon, bold, italic, color, enabled)
		return


	def add_menu(self, label):
		return add_menu(self.path + [label])
		return


	def add_qmenu(self, label, menu):
		from PySide6.QtGui import QCursor
		qt_application()
		return self.add_item(label, lambda: menu.popup(QCursor.pos()))
		return


class _Writer:
	def __init__(self, original):
		self.original = original
		self.encoding = "utf-8"
		return


	def write(self, text):
		if text:
			_log(text)
		if self.original is not None:
			try:
				self.original.write(text)
			except (OSError, UnicodeError):
				pass  # The host log already has the text, even without a usable console.
		return len(text)
		return


	def flush(self):
		if self.original is not None:
			try:
				self.original.flush()
			except OSError:
				pass  # GUI applications may not have an attached console.
		return


def _pump_qt():
	global _qt_app
	events_pending = _dispatch_events()
	callbacks, _callbacks[:] = _callbacks[:], []
	for callback, args, kwargs in callbacks:
		try:
			_schedule_callback(callback(*args, **kwargs))
		except Exception:
			import traceback
			log(traceback.format_exc())
	if _async_loop is not None and not _async_loop.is_running():
		_async_loop.call_soon(_async_loop.stop)
		_async_loop.run_forever()
	if _qt_app is None and "PySide6.QtWidgets" in _sys.modules:
		_qt_app = _sys.modules["PySide6.QtWidgets"].QApplication.instance()
	if _qt_app is not None:
		from PySide6.QtCore import QCoreApplication, QEvent, QEventLoop
		if _sys.platform == "win32":
			# winit already dispatches the thread's Win32 messages, including Qt's
			# native windows and timers. Re-entering that queue from WM_PAINT can
			# starve winit's redraws. Only flush Qt's own posted events here.
			QCoreApplication.sendPostedEvents(None, 0)
		else:
			_qt_app.processEvents(QEventLoop.ProcessEventsFlag.AllEvents, 2)
		QCoreApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)
	return _qt_app is not None or bool(_tasks) or bool(_requests) or events_pending
	return


_sys.stdout = _Writer(_sys.stdout)
_sys.stderr = _Writer(_sys.stderr)
