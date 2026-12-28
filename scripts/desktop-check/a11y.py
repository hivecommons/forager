#!/usr/bin/env python3
"""Read and press what is on screen through the accessibility interface.

This is the interface a screen reader uses (AT-SPI), so it works on Wayland
and presses a button as its "activate" action, with no pointer.

  a11y.py dump                    print what every open window says
  a11y.py click <app> <name>...   press the first button of <app> that has
                                  one of the names; exit 1 when there is none
"""
import sys

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi  # noqa: E402

DEPTH_LIMIT = 60
NODE_LIMIT = 20000
BUTTONS = ('push button', 'button')


def walk(node, depth=0, seen=None):
    seen = seen if seen is not None else [0]
    if node is None or depth > DEPTH_LIMIT or seen[0] > NODE_LIMIT:
        return
    seen[0] += 1
    yield depth, node
    try:
        count = node.get_child_count()
    except Exception:  # an application that went away
        return
    for index in range(count):
        try:
            child = node.get_child_at_index(index)
        except Exception:
            continue
        yield from walk(child, depth + 1, seen)


def applications():
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is not None:
            yield app


def dump():
    for app in applications():
        print(f'== {app.get_name()}')
        for depth, node in walk(app):
            try:
                role, name = node.get_role_name(), node.get_name()
            except Exception:
                continue
            if name:
                print(f'{"  " * min(depth, 12)}{role}: {name}')


def click(app_name, names):
    for app in applications():
        if (app.get_name() or '').lower() != app_name.lower():
            continue
        for _, node in walk(app):
            try:
                role, name = node.get_role_name(), node.get_name()
                if role in BUTTONS and name in names and \
                        node.get_state_set().contains(Atspi.StateType.SHOWING) and \
                        node.get_state_set().contains(Atspi.StateType.SENSITIVE):
                    node.do_action(0)
                    print(f'pressed "{name}" in {app_name}')
                    return 0
            except Exception:
                continue
    return 1


if __name__ == '__main__':
    if sys.argv[1:2] == ['dump']:
        dump()
    elif sys.argv[1:2] == ['click'] and len(sys.argv) > 3:
        sys.exit(click(sys.argv[2], sys.argv[3:]))
    else:
        sys.exit(__doc__)
