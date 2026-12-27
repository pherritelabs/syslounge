import { boot } from "./boot.js";
import { liveSource } from "./feed.js";

boot(liveSource());
