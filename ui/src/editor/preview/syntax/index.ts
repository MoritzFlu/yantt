import type { Syntax } from "../../../registry";
import { colourSyntax } from "./colour";
import { imageSyntaxes } from "./images";
import { linkSyntaxes } from "./links";
import { blockSyntaxes } from "./structure";

/** Syntaxes of M2-B1: lists, tasks, quotes, rules, links, images, colour spans. */
export const structureSyntaxes: Syntax[] = [...blockSyntaxes, ...linkSyntaxes, ...imageSyntaxes, colourSyntax];
