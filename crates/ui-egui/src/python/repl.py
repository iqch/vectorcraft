"""Persistent local REPL, independent of the deployed vectorcraft facade."""
import code as _code
import contextlib as _contextlib
import io as _io
import traceback as _traceback
import vectorcraft as _vectorcraft

_console = _code.InteractiveConsole(
	locals={"__name__": "__main__", "vectorcraft": _vectorcraft, "vc": _vectorcraft},
	filename="<VectorCraft Python Console>",
)


def _push(source):
	output = _io.StringIO()
	more = False
	with _contextlib.redirect_stdout(output), _contextlib.redirect_stderr(output):
		try:
			for line in source.replace("\r\n", "\n").replace("\r", "\n").split("\n"):
				more = _console.push(line)
		except BaseException:
			# InteractiveConsole deliberately propagates SystemExit; it must not
			# escape the local console or terminate the editor.
			_console.resetbuffer()
			_traceback.print_exc()
			more = False
	return output.getvalue(), more


def _reset():
	_console.resetbuffer()
	return
