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


async def rasterize_region_async(name="AREA", width=1024, height=1024, exclude=False, *, objects=None):
	"""Exact dimensions, independent X/Y scale, transparent RGBA8 PNG bytes."""
	import base64
	params = {"name": name, "width": width, "height": height, "exclude": exclude}
	if objects is not None:
		params["objects"] = _raster_object_list(objects)
	result = await execute_async("document.rasterRegion", params)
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


def rasterize_region(name="AREA", width=1024, height=1024, exclude=False, *, objects=None):
	import base64
	params = {"name": name, "width": width, "height": height, "exclude": exclude}
	if objects is not None:
		params["objects"] = _raster_object_list(objects)
	result = execute("document.rasterRegion", params)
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


def _raster_object_list(objects):
	if not isinstance(objects, (list, tuple)) or len(objects) > 100000:
		raise ValueError("objects must be a list of at most 100000 object names")
	if any(not isinstance(name, str) or len(name.encode("utf-8")) > 16384 for name in objects):
		raise ValueError("Object names must be strings of at most 16384 UTF-8 bytes")
	if sum(len(name.encode("utf-8")) for name in objects) > 16777216:
		raise ValueError("Object name list exceeds 16 MiB")
	return list(dict.fromkeys(objects))
	return


def _raster_path_part(name):
	if not name:
		return "%EMPTY"
	result = []
	for index, char in enumerate(name):
		if char in "%./#*?@" or ord(char) < 32 or ord(char) == 127 or (index == 0 and char == "-"):
			result.append(f"%{ord(char):02X}")
		else:
			result.append(char)
	return "".join(result)
	return


def _raster_patterns(value):
	if value is None:
		return ()
	if isinstance(value, str):
		value = [value]
	if not isinstance(value, (list, tuple)) or len(value) > 4096 or any(not isinstance(p, str) or len(p.encode("utf-8")) > 16384 for p in value):
		raise ValueError("Selectors must be a string or at most 4096 string patterns")
	return tuple(value)
	return


def _raster_tree():
	from collections import Counter
	rows = []
	stack = [(node, "", "", None, None, True, 0) for node in reversed(get_object_tree())]
	total_bytes = 0
	while stack:
		item = stack.pop()
		if isinstance(item, int):
			rows[item]["end"] = len(rows)
			continue
		node, layer, path, layer_index, parent, visible, depth = item
		if depth > 128 or len(rows) >= 100000:
			raise ValueError("Object tree exceeds filtering limits (100000 nodes, depth 128)")
		part = _raster_path_part(node["name"])
		is_layer = node.get("kind") == "Layer"
		index = len(rows)
		raw_layer = rows[parent]["raw_layer"] if parent is not None else ""
		raw_path = rows[parent]["raw_path"] if parent is not None else ""
		if is_layer:
			layer, path, layer_index = ".".join(filter(None, (layer, part))), "", index
			raw_layer, raw_path = ".".join(filter(None, (raw_layer, node["name"]))), ""
		else:
			path = ".".join(filter(None, (path, part)))
			raw_path = ".".join(filter(None, (raw_path, node["name"])))
		qualified = f"#{layer}/{path}"
		total_bytes += len(qualified.encode("utf-8"))
		if len(qualified.encode("utf-8")) > 16384 or total_bytes > 16777216:
			raise ValueError("Qualified object paths exceed filtering size limits")
		visible = visible and node.get("visible", True)
		rows.append({"id": node["id"], "name": part, "raw_name": node["name"], "raw_layer": raw_layer, "raw_path": raw_path, "layer": layer, "path": path, "qualified": qualified, "is_layer": is_layer, "layer_index": layer_index, "parent": parent, "visible": visible, "end": index + 1})
		stack.append(index)
		for child in reversed(node.get("children", [])):
			stack.append((child, layer, path, layer_index, index, visible, depth + 1))
	counts = Counter(row["qualified"] for row in rows if not row["is_layer"])
	for row in rows:
		if not row["is_layer"] and counts[row["qualified"]] > 1:
			row["qualified"] += f"@{row['id']}"
	return rows
	return


def resolve_objects(layers=None, add=None, exclude=None, visible_only=True):
	"""Resolve layer/object selectors to exact #Root.Sub/Group.Object paths."""
	from fnmatch import fnmatchcase
	if not isinstance(visible_only, bool):
		raise ValueError("visible_only must be boolean")
	rows = _raster_tree()
	layer_patterns = ("*",) if layers is None and add is None else _raster_patterns(layers)
	add_patterns, exclude_patterns = _raster_patterns(add), _raster_patterns(exclude)
	def matches(pattern, value):
		return fnmatchcase(value, pattern.replace("[", "[[]"))
		return
	def expanded(indices):
		end = 0
		for index in indices:
			if index >= end:
				end = rows[index]["end"]
				yield from range(index, end)
		return
	def object_hits(pattern):
		if pattern.startswith("#"):
			layer_pattern, slash, object_pattern = pattern[1:].partition("/")
			object_pattern = object_pattern if slash else "*"
			return [i for i, r in enumerate(rows) if not r["is_layer"] and (matches(layer_pattern, r["layer"]) or matches(layer_pattern, r["raw_layer"])) and any(matches(object_pattern, value) for value in (r["path"], r["raw_path"], r["qualified"].partition("/")[2], f"{r['path']}@{r['id']}"))]
		return [i for i, r in enumerate(rows) if not r["is_layer"] and any(matches(pattern, value) for value in (r["name"], r["raw_name"], r["path"], r["raw_path"]))]
		return
	selected_layers = set()
	for pattern in layer_patterns:
		remove, pattern = pattern.startswith("-"), pattern.removeprefix("-")
		hits = [i for i, r in enumerate(rows) if r["is_layer"] and (matches(pattern, r["layer"]) or matches(pattern, r["raw_layer"]))]
		affected = {i for i in expanded(hits) if rows[i]["is_layer"]}
		if matches(pattern, ""):
			affected.add(None)
		selected_layers.difference_update(affected) if remove else selected_layers.update(affected)
	selected = {i for i, r in enumerate(rows) if not r["is_layer"] and r["layer_index"] in selected_layers}
	for pattern in add_patterns:
		remove, pattern = pattern.startswith("-"), pattern.removeprefix("-")
		affected = set(expanded(object_hits(pattern)))
		selected.difference_update(affected) if remove else selected.update(affected)
	excluded = set()
	for pattern in exclude_patterns:
		remove, pattern = pattern.startswith("-"), pattern.removeprefix("-")
		affected = set(expanded(object_hits(pattern)))
		excluded.difference_update(affected) if remove else excluded.update(affected)
	selected.difference_update(excluded)
	selected = {i for i in selected if not rows[i]["is_layer"] and (not visible_only or rows[i]["visible"])}
	for index in tuple(selected):
		parent = rows[index]["parent"]
		while parent is not None:
			if not rows[parent]["is_layer"]:
				selected.add(parent)
			parent = rows[parent]["parent"]
	return _raster_object_list([rows[i]["qualified"] for i in sorted(selected)])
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


def add_menu(path, before="Help", *, icon="", monochrome=False, icon_color=None):
	path = _path(path)
	_register_menu(path, before)
	if icon:
		_menu_icon(path, icon, monochrome, _icon_rgba(icon_color))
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


def add_qmenu(menu, path=None, before="Help", *, icon="", monochrome=False, icon_color=None):
	"""Attach a real QMenu, keeping its QAction icons, fonts and signals."""
	from PySide6.QtGui import QCursor
	qt_application()
	result = add_menu(path or menu.title(), before=before, icon=icon, monochrome=monochrome, icon_color=icon_color)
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


	def add_item(self, label, callback, *, icon="", bold=False, italic=False, color=None, enabled=True, monochrome=False, icon_color=None):
		"""icon: an asset name (default .png); color is text RGB, icon_color is RGB/RGBA."""
		if not callable(callback):
			raise TypeError("callback must be callable")
		return _add_item(self.path, label, callback, icon, bold, italic, color, enabled, monochrome, _icon_rgba(icon_color))
		return


	def add_menu(self, label, *, icon="", monochrome=False, icon_color=None):
		return add_menu(self.path + [label], icon=icon, monochrome=monochrome, icon_color=icon_color)
		return


	def set_icon(self, icon="", *, monochrome=False, icon_color=None):
		_menu_icon(self.path, icon, monochrome, _icon_rgba(icon_color))
		return


	def add_qmenu(self, label, menu, *, icon="", monochrome=False, icon_color=None):
		from PySide6.QtGui import QCursor
		qt_application()
		return self.add_item(label, lambda: menu.popup(QCursor.pos()), icon=icon, monochrome=monochrome, icon_color=icon_color)
		return


def _icon_rgba(color):
	if color is None:
		return None
	color = tuple(color)
	if len(color) not in (3, 4) or any(not isinstance(v, int) or isinstance(v, bool) or not 0 <= v <= 255 for v in color):
		raise ValueError("Icon color must be an RGB or RGBA tuple of integers in 0..255")
	return color + (255,) if len(color) == 3 else color
	return


def asset_icon_path(name):
	"""Resolve a file name under VECTORCRAFT_ASSETS/icons; no extension means .png."""
	return _asset_path(name)
	return


class StatusIcon:
	"""The session indicator above the bottom-right readouts; independent of documents."""
	def __init__(self):
		self._name = ""
		self._visible = False
		self._renderer = None
		self._dirty = False
		self._running = False
		return


	@property
	def name(self):
		return self._name
		return


	@property
	def visible(self):
		return self._visible
		return


	@property
	def running(self):
		return self._running
		return


	def set(self, name, *, tooltip="", monochrome=False, color=None):
		_status_icon(name, tooltip, monochrome, _icon_rgba(color))
		self._release_renderer()
		self._name, self._visible = name, True
		return self
		return


	def set_color(self, color=None, *, monochrome=False):
		_status_icon_color(_icon_rgba(color), monochrome)
		return


	def show(self):
		_status_icon_visible(True)
		self._visible = True
		if self._renderer is not None:
			self._renderer.setAnimationEnabled(self._running)
			self._dirty = True
		return


	def hide(self):
		_status_icon_visible(False)
		self._visible = False
		if self._renderer is not None:
			self._renderer.setAnimationEnabled(False)
		return


	def clear(self):
		_status_icon_clear()
		self._release_renderer()
		self._name, self._visible = "", False
		return


	def _release_renderer(self):
		if self._renderer is not None:
			self._renderer.setAnimationEnabled(False)
			self._renderer.repaintNeeded.disconnect(self._invalidate)
			self._renderer.deleteLater()
		self._renderer, self._running, self._dirty = None, False, False
		return


	def _invalidate(self):
		self._dirty = True
		return


	def start(self):
		"""Play embedded SVG animation using optional PySide6.QtSvg (Qt 6.7+)."""
		path = asset_icon_path(self._name)
		if not path.lower().endswith(".svg"):
			raise ValueError("Animation requires an SVG icon")
		if self._renderer is None:
			qt_application()
			from PySide6.QtSvg import QSvgRenderer
			from PySide6.QtCore import Qt
			renderer = QSvgRenderer()
			if not hasattr(renderer, "setAnimationEnabled"):
				raise RuntimeError("SVG animation requires PySide6 with Qt 6.7 or newer")
			renderer.setAnimationEnabled(False)
			if not renderer.load(path) or not renderer.animated():
				renderer.deleteLater()
				raise ValueError("SVG has no animation supported by QtSvg")
			renderer.setAspectRatioMode(Qt.AspectRatioMode.KeepAspectRatio)
			renderer.setFramesPerSecond(30)
			renderer.repaintNeeded.connect(self._invalidate)
			self._renderer = renderer
		self._running, self._dirty = True, True
		self._renderer.setAnimationEnabled(self._visible)
		return


	def stop(self):
		if self._renderer is not None:
			self._renderer.setAnimationEnabled(False)
		self._running, self._dirty = False, False
		return


	def _render_if_needed(self):
		if self._renderer is None or not self._visible or not self._dirty:
			return
		from PySide6.QtCore import QRectF
		from PySide6.QtGui import QImage, QPainter
		image = QImage(128, 128, QImage.Format.Format_RGBA8888)
		image.fill(0)
		painter = QPainter(image)
		try:
			self._renderer.render(painter, QRectF(0, 0, 128, 128))
		finally:
			painter.end()
		self._dirty = False
		_status_icon_frame(128, 128, bytes(image.constBits()))
		return


status_icon = StatusIcon()


_external_windows = {}
_external_window_filter = None


def _native_window_owner(winid, owner=None):
	import ctypes
	from ctypes import wintypes
	user32 = ctypes.WinDLL("user32", use_last_error=True)
	get_long = user32.GetWindowLongPtrW if ctypes.sizeof(ctypes.c_void_p) == 8 else user32.GetWindowLongW
	get_long.argtypes, get_long.restype = (wintypes.HWND, ctypes.c_int), ctypes.c_ssize_t
	current = get_long(winid, -8)
	if owner is not None and current != owner:
		set_long = user32.SetWindowLongPtrW if ctypes.sizeof(ctypes.c_void_p) == 8 else user32.SetWindowLongW
		set_long.argtypes, set_long.restype = (wintypes.HWND, ctypes.c_int, ctypes.c_ssize_t), ctypes.c_ssize_t
		ctypes.set_last_error(0)
		previous = set_long(winid, -8, owner)
		error = ctypes.get_last_error()
		if not previous and error:
			raise ctypes.WinError(error)
	return current
	return


def _track_external_window(window, owner, app):
	global _external_window_filter
	from PySide6.QtCore import QObject, QEvent
	if _external_window_filter is None:
		class OwnerFilter(QObject):
			def eventFilter(self, watched, event):
				if event.type() in (QEvent.Type.Close, QEvent.Type.Hide):
					entry = _external_windows.get(id(watched))
					if entry is not None:
						# Close/Hide runs inside Qt's native dispatch. Do not activate
						# the winit owner while tearing down the Qt window.
						try:
							_native_window_owner(int(watched.winId()), 0)
						except OSError as error:
							log(f"Cannot detach external window: {error}")
				return False
				return
		_external_window_filter = OwnerFilter(app)
	key = id(window)
	if key not in _external_windows:
		window.installEventFilter(_external_window_filter)
		window.destroyed.connect(lambda *_: _external_windows.pop(key, None))
	_external_windows[key] = (window, owner)
	app.setQuitOnLastWindowClosed(False)
	return


def _sync_external_windows():
	# Only touch visible, live Qt windows after posted events/deletions have finished.
	# Qt may reset the native owner during show() or HWND recreation.
	from shiboken6 import isValid
	for key, (window, owner) in tuple(_external_windows.items()):
		if not isValid(window):
			_external_windows.pop(key, None)
		elif window.isVisible():
			_native_window_owner(int(window.winId()), owner)
	return


def _parent_qt_window(winid, owner):
	# Tell Qt about the owner as well: show()/window-flag changes can replace HWNDs.
	if "PySide6.QtGui" not in _sys.modules:
		return False
	from PySide6.QtGui import QGuiApplication, QWindow
	app = QGuiApplication.instance()
	if app is None:
		return False
	window = next((w for w in app.allWindows() if int(w.winId()) == winid), None)
	if window is None:
		return False
	if _sys.platform == "win32":
		# Never give Qt a foreign representation of winit's main window on Windows.
		# Keep the association across show/recreation using the host's safe tick.
		_track_external_window(window, owner, app)
		return True
	if not hasattr(window, "_vectorcraft_owner"):
		window._vectorcraft_owner = QWindow.fromWinId(owner)
	if window._vectorcraft_owner is None:
		raise RuntimeError("The platform cannot wrap the main native window")
	window.setTransientParent(window._vectorcraft_owner)
	return True
	return


def parent_external_window_to_main(winid):
	"""Make a native top-level tool window owned by VectorCraft; does not dock its contents."""
	winid = int(winid)
	owner = _main_window_id()
	if not winid or winid == owner:
		raise ValueError("Expected a separate native tool window")
	if _sys.platform == "win32":
		import ctypes
		import os
		from ctypes import wintypes
		user32 = ctypes.WinDLL("user32", use_last_error=True)
		user32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
		user32.GetWindowThreadProcessId.restype = wintypes.DWORD
		pid = wintypes.DWORD()
		if not user32.GetWindowThreadProcessId(winid, ctypes.byref(pid)) or pid.value != os.getpid():
			raise ValueError("Expected a valid window belonging to the VectorCraft process")
		get_long = user32.GetWindowLongPtrW if ctypes.sizeof(ctypes.c_void_p) == 8 else user32.GetWindowLongW
		get_long.argtypes, get_long.restype = (wintypes.HWND, ctypes.c_int), ctypes.c_ssize_t
		if get_long(winid, -16) & 0x40000000:
			raise ValueError("Expected a top-level window, not a child widget")
		_parent_qt_window(winid, owner)
		_native_window_owner(winid, owner)
	else:
		qt_application()
		if not _parent_qt_window(winid, owner):
			raise ValueError("Expected a Qt window belonging to this process")
	if _remote_qt_enabled():
		_remote_qt_register(winid)
	return


_remote_qt_windows = {}
_remote_qt_next_id = 1
_remote_qt_filter = None
_remote_qt_mouse = {"buttons": 0, "target": None, "hover": None, "position": None, "keys": {}, "last_click": None}


def _remote_qt_enabled():
	import os
	return bool(os.environ.get("VECTORCRAFT_REMOTE_SESSION"))
	return


def _remote_qt_widget(key):
	from shiboken6 import isValid
	entry = _remote_qt_windows.get(int(key))
	widget = entry[0]() if entry else None
	return widget if widget is not None and isValid(widget) else None
	return


def _remote_qt_add(widget, parent=0, prepare=True):
	global _remote_qt_next_id
	import weakref
	from PySide6.QtCore import Qt
	for key in tuple(_remote_qt_windows):
		if _remote_qt_widget(key) is widget:
			return key
	if len(_remote_qt_windows) >= 16:
		raise RuntimeError("At most 16 registered Qt surfaces are supported in a remote session")
	key = _remote_qt_next_id
	_remote_qt_next_id += 1
	# Qt owns transient popup objects; retain their Python wrapper until destroyed.
	_remote_qt_windows[key] = ((lambda widget=widget: widget) if parent else weakref.ref(widget), int(parent))
	widget.destroyed.connect(lambda *_: _remote_qt_windows.pop(key, None))
	# QWidget rendering remains active, but the OS must not present a second window.
	visible = widget.isVisible()
	if visible and prepare:
		widget.hide()
	widget.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen, True)
	if visible and prepare:
		widget.show()
	return key
	return


def _remote_qt_register(winid):
	global _remote_qt_filter
	from PySide6.QtCore import QObject, QEvent, Qt
	from PySide6.QtWidgets import QApplication, QWidget
	app = QApplication.instance()
	widget = next((w for w in QApplication.topLevelWidgets() if int(w.winId()) == int(winid)), None)
	if widget is None:
		raise ValueError("Remote composition requires a QWidget top-level window; QWindow/Qt Quick is not supported")
	for child in [widget, *widget.findChildren(QWidget)]:
		if child.inherits("QOpenGLWidget"):
			raise ValueError(f"Remote QWidget composition cannot capture {child.metaObject().className()}; use a raster QWidget viewport")
	if _remote_qt_filter is None:
		class RemoteFilter(QObject):
			def eventFilter(self, watched, event):
				if isinstance(watched, QWidget) and watched.isWindow() and event.type() == QEvent.Type.Show and watched.windowType() in (Qt.WindowType.Popup, Qt.WindowType.ToolTip):
					parent = watched.parentWidget()
					while parent is not None:
						owner = next((key for key in tuple(_remote_qt_windows) if _remote_qt_widget(key) is parent), None)
						if owner is not None:
							# Set the attribute before the native popup is presented; don't hide/re-show inside Show.
							watched.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen, True)
							_remote_qt_add(watched, owner, prepare=False)
							break
						parent = parent.parentWidget()
				return False
				return
		_remote_qt_filter = RemoteFilter(app)
		app.installEventFilter(_remote_qt_filter)
	_remote_qt_add(widget)
	return


def _remote_qt_modifiers(values):
	from PySide6.QtCore import Qt
	result = Qt.KeyboardModifier.NoModifier
	for field, flag in (("shift", Qt.KeyboardModifier.ShiftModifier), ("ctrl", Qt.KeyboardModifier.ControlModifier), ("alt", Qt.KeyboardModifier.AltModifier), ("meta", Qt.KeyboardModifier.MetaModifier)):
		if values.get(field, False):
			result |= flag
	return result
	return


def _remote_qt_reset():
	from PySide6.QtCore import QCoreApplication, QEvent, QPointF, Qt
	from PySide6.QtGui import QMouseEvent, QKeyEvent, QInputMethodEvent
	from PySide6.QtWidgets import QApplication
	from shiboken6 import isValid
	state = _remote_qt_mouse
	target = state["target"]
	if target is not None and isValid(target):
		pos = state["position"] or QPointF()
		for button in (Qt.MouseButton.LeftButton, Qt.MouseButton.RightButton, Qt.MouseButton.MiddleButton, Qt.MouseButton.BackButton, Qt.MouseButton.ForwardButton):
			if state["buttons"] & button.value:
				state["buttons"] &= ~button.value
				QCoreApplication.sendEvent(target, QMouseEvent(QEvent.Type.MouseButtonRelease, pos, QPointF(target.mapToGlobal(pos.toPoint())), button, Qt.MouseButton(state["buttons"]), Qt.KeyboardModifier.NoModifier))
	for key, receiver in tuple(state["keys"].items()):
		if isValid(receiver):
			QCoreApplication.sendEvent(receiver, QKeyEvent(QEvent.Type.KeyRelease, key, Qt.KeyboardModifier.NoModifier))
	focus = QApplication.focusWidget()
	if focus is not None and any(_remote_qt_widget(key) is focus.window() for key in tuple(_remote_qt_windows)):
		QCoreApplication.sendEvent(focus, QInputMethodEvent())
		focus.clearFocus()
	for key, (_, parent) in tuple(_remote_qt_windows.items()):
		widget = _remote_qt_widget(key)
		if parent and widget is not None:
			widget.hide()
	state.update(buttons=0, target=None, hover=None, position=None, keys={}, last_click=None)
	return


def _remote_qt_event(command):
	from PySide6.QtCore import QCoreApplication, QEvent, QPoint, QPointF, Qt
	from PySide6.QtGui import QMouseEvent, QWheelEvent, QKeyEvent, QInputMethodEvent, QEnterEvent
	from PySide6.QtWidgets import QApplication
	from shiboken6 import isValid
	import time
	kind = command.get("type")
	if kind == "reset":
		_remote_qt_reset()
		return
	if kind == "leave":
		hover = _remote_qt_mouse["hover"]
		if hover is not None and isValid(hover):
			QCoreApplication.sendEvent(hover, QEvent(QEvent.Type.Leave))
		_remote_qt_mouse["hover"] = None
		return
	widget = _remote_qt_widget(command.get("window", 0))
	if widget is None or not widget.isVisible():
		return
	state = _remote_qt_mouse
	mods = _remote_qt_modifiers(command.get("modifiers", {}))
	if kind == "close":
		_remote_qt_reset()
		widget.close()
		return
	if kind == "resize":
		widget.resize(max(64, min(4096, int(command["width"]))), max(40, min(4096, int(command["height"]))))
		return
	if kind in ("move", "button", "wheel"):
		point = QPointF(float(command["x"]), float(command["y"]))
		target = state["target"]
		if target is None or not isValid(target):
			target = widget.childAt(point.toPoint()) or widget
		local = QPointF(target.mapFrom(widget, point.toPoint()))
		global_pos = QPointF(widget.mapToGlobal(point.toPoint()))
		state["position"] = local
		buttons = Qt.MouseButton(state["buttons"])
		if kind == "wheel":
			dx, dy = float(command["dx"]), float(command["dy"])
			unit = command.get("unit", "Point")
			pixel = QPoint(round(dx), round(dy)) if unit == "Point" else QPoint()
			angle = QPoint(round(dx * 120), round(dy * 120)) if unit == "Line" else QPoint()
			if unit == "Page":
				pixel = QPoint(round(dx * widget.width()), round(dy * widget.height()))
			QCoreApplication.sendEvent(target, QWheelEvent(local, global_pos, pixel, angle, buttons, mods, Qt.ScrollPhase.NoScrollPhase, False))
			return
		if kind == "move":
			previous = state["hover"]
			if previous is not target:
				if previous is not None and isValid(previous):
					QCoreApplication.sendEvent(previous, QEvent(QEvent.Type.Leave))
				QCoreApplication.sendEvent(target, QEnterEvent(local, point, global_pos))
				state["hover"] = target
			QCoreApplication.sendEvent(target, QMouseEvent(QEvent.Type.MouseMove, local, global_pos, Qt.MouseButton.NoButton, buttons, mods))
			return
		button = {"Primary": Qt.MouseButton.LeftButton, "Secondary": Qt.MouseButton.RightButton, "Middle": Qt.MouseButton.MiddleButton, "Extra1": Qt.MouseButton.BackButton, "Extra2": Qt.MouseButton.ForwardButton}[command["button"]]
		pressed = bool(command["pressed"])
		if pressed:
			state["target"] = target
			state["buttons"] |= button.value
			if target.focusPolicy() != Qt.FocusPolicy.NoFocus:
				target.setFocus(Qt.FocusReason.MouseFocusReason)
		else:
			state["buttons"] &= ~button.value
		event_type = QEvent.Type.MouseButtonPress if pressed else QEvent.Type.MouseButtonRelease
		if pressed:
			last = state["last_click"]
			now = time.monotonic()
			count = command.get("clickCount", 0)
			if count == 2 or (count == 0 and last is not None and last[0] is target and last[1] == button and now - last[2] <= QApplication.doubleClickInterval() / 1000 and (local - last[3]).manhattanLength() < 5):
				event_type = QEvent.Type.MouseButtonDblClick
				state["last_click"] = None
			else:
				state["last_click"] = (target, button, now, local)
		QCoreApplication.sendEvent(target, QMouseEvent(event_type, local, global_pos, button, Qt.MouseButton(state["buttons"]), mods))
		if not state["buttons"]:
			state["target"] = None
		return
	popup = QApplication.activePopupWidget()
	if popup is not None and any(_remote_qt_widget(key) is popup for key in tuple(_remote_qt_windows)):
		widget = popup
	target = widget.focusWidget() or widget
	if kind == "key":
		name = command["key"]
		name = {"ArrowLeft": "Left", "ArrowRight": "Right", "ArrowUp": "Up", "ArrowDown": "Down", "Backspace": "Backspace", "Enter": "Return", "Space": "Space"}.get(name, name)
		if name.startswith("Num") and len(name) == 4:
			name = name[-1]
		key = getattr(Qt.Key, "Key_" + name, Qt.Key.Key_unknown)
		pressed = bool(command["pressed"])
		if pressed:
			state["keys"][int(key)] = target
		else:
			target = state["keys"].pop(int(key), target)
		if isValid(target):
			QCoreApplication.sendEvent(target, QKeyEvent(QEvent.Type.KeyPress if pressed else QEvent.Type.KeyRelease, key, mods, "", bool(command.get("repeat", False))))
	elif kind == "text":
		QCoreApplication.sendEvent(target, QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_unknown, mods, command["text"]))
	elif kind == "ime":
		event = QInputMethodEvent(command.get("preedit", ""), [])
		if "commit" in command:
			event.setCommitString(command["commit"])
		QCoreApplication.sendEvent(target, event)
	return


def _remote_qt_step(commands_json, capture):
	# Called by the host on the Qt thread, inside the normal Python session boundary.
	import json
	if not _remote_qt_enabled() or "PySide6.QtWidgets" not in _sys.modules:
		return [] if capture else None
	commands = json.loads(commands_json)
	if not isinstance(commands, list) or len(commands) > 1024:
		raise ValueError("Remote Qt command budget exceeded")
	for command in commands:
		_remote_qt_event(command)
	if not capture:
		return None
	from PySide6.QtGui import QImage
	from PySide6.QtCore import QPoint
	frames = []
	budget = 64 * 1024 * 1024
	for key, (_, parent) in tuple(_remote_qt_windows.items()):
		widget = _remote_qt_widget(key)
		if widget is None:
			_remote_qt_windows.pop(key, None)
			continue
		if not widget.isVisible():
			continue
		width, height = widget.width(), widget.height()
		if width < 1 or height < 1 or width > 4096 or height > 4096 or width * height * widget.devicePixelRatioF() ** 2 * 4 > budget:
			continue
		image = widget.grab().toImage().convertToFormat(QImage.Format.Format_RGBA8888)
		if image.isNull() or image.sizeInBytes() > budget:
			continue
		budget -= image.sizeInBytes()
		owner = _remote_qt_widget(parent) if parent else None
		offset = widget.mapToGlobal(QPoint()) - owner.mapToGlobal(QPoint()) if owner is not None else QPoint()
		frames.append((key, widget.windowTitle(), width, height, image.width(), image.height(), bytes(image.constBits()), parent, offset.x(), offset.y()))
	return frames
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
		if _sys.platform == "win32" and _external_windows:
			_sync_external_windows()
	try:
		status_icon._render_if_needed()
	except Exception:
		status_icon.stop()
		import traceback
		log(traceback.format_exc())
	return _qt_app is not None or bool(_tasks) or bool(_requests) or events_pending
	return


_sys.stdout = _Writer(_sys.stdout)
_sys.stderr = _Writer(_sys.stderr)
