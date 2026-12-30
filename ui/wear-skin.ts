// Puts the skin on this page and keeps it current. Every page of the app window
// loads this module, so that an open tab puts on another skin as soon as the
// choice or the hive changes. In Forager's own window there is no skin to wear,
// so there this does nothing.

import { followSkin } from "./skin.js";

followSkin();
