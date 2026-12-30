// Keeps the skin on this page current. Every page but that of a live session
// loads this module, so that an open tab puts on another skin as soon as the
// choice or the hive changes. In Forager's own window there is no skin to wear,
// so there this does nothing.
//
// A session tab is told only about its own session. The server refuses it the
// stream of Forager's state, and the page would then say that Forager is not
// running. It has the skin of the time it was loaded.

import { followSkin } from "./skin.js";

followSkin();
