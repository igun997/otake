import { readStorage, writeStorage } from '../storage';
import { viewport } from './viewport.svelte';

export type DialogName =
  | 'settings'
  | 'quick'
  | 'palette'
  | 'search'
  | 'tags'
  | 'workspaces'
  | 'new-workspace'
  | 'open-folder'
  | 'clone';
export type ViewMode = 'edit' | 'read';
/** In a phone-sized window the details panel is a drawer from the right. */
export type DrawerSide = 'right';
/**
 * What is in front. A wide window knows `home`, `agent` (the agent's page) and `view` (the open
 * tab); a phone-sized one shows one place at a time, so the file list and the person have a
 * screen each too. A `plugin` place is a page view of a plugin, named by `pluginPage`.
 */
export type Place = 'home' | 'files' | 'agent' | 'tasks' | 'schedules' | 'you' | 'view' | 'plugin';

const MODE_KEY = 'otake.mode';

export type ScrollRequest = { path: string; line: number; seq: number };
export type TagRequest = { tag: string; seq: number };
/** Sidebar tree: show a file or folder; `expand` opens a folder, `rename` starts its inline rename. */
export type TreeRequest = { path: string; expand: boolean; rename: boolean; seq: number };

class UiStore {
  leftOpen = $state(true);
  /** The details panel opens by default only where the page keeps room beside it. */
  rightOpen = $state(typeof window === 'undefined' || window.innerWidth >= 1100);
  /** The agent's sheet is open over the page. */
  agentSheet = $state(false);
  /** The sheet was asked for from the keyboard: it comes without its motion. */
  agentInstant = $state(false);
  place = $state<Place>('home');
  /** The drawer that is open in a phone-sized window; the page is inert under it. */
  drawer = $state<DrawerSide | null>(null);
  mode = $state<ViewMode>(readStorage(MODE_KEY) === 'read' ? 'read' : 'edit');
  dialog = $state<DialogName | null>(null);
  /** Id of the settings section to bring into view when the settings dialog opens. */
  settingsSection = $state<string | null>(null);
  /** Outline click: scroll the open note to a 1-based line. */
  scrollRequest = $state<ScrollRequest | null>(null);
  /** Note whose title should open in rename mode. */
  pendingRename = $state<string | null>(null);
  /** Tags dialog: select a tag. */
  tagRequest = $state<TagRequest | null>(null);
  /** Sidebar tree: reveal a file or folder (consumed by the tree). */
  treeRequest = $state<TreeRequest | null>(null);
  /** Incremented to move focus into the search input. */
  searchFocusSeq = $state(0);
  /** Incremented to open the find bar of the note being edited (a touch screen has no Ctrl+F). */
  findSeq = $state(0);
  /** Path of the note whose body should take focus: a new note, or a title finished in Editing mode. */
  editorFocusPath = $state<string | null>(null);
  /** The page view of a plugin in the main area, when `place` is `plugin`. */
  pluginPage = $state<{ plugin: string; view: string } | null>(null);
  /** The page on screen has the agent beside it, so the dock at its foot is not needed. */
  agentBeside = $state(false);
  /** The file view of a plugin in its dialog, for one file. */
  pluginFile = $state<{ plugin: string; view: string; path: string } | null>(null);

  #seq = 0;
  /** Where a phone came from, newest last: the back arrow and the system's back walk it. */
  #trail: { place: Place; key: string | null }[] = [];
  /** The tab in front of a phone-sized window while `place` is `view`. */
  #viewKey: string | null = null;

  constructor() {
    if (typeof window === 'undefined') return;
    // The system's back (a phone's button or swipe) goes where the back arrow goes.
    window.addEventListener('popstate', () => {
      if (viewport.compact) this.stepBack();
    });
  }

  setMode(mode: ViewMode): void {
    this.mode = mode;
    writeStorage(MODE_KEY, mode);
  }

  toggleMode(): void {
    this.setMode(this.mode === 'edit' ? 'read' : 'edit');
  }

  /** The sidebar is on screen. A phone-sized window has none: its places are in the bar at the foot. */
  get sidebarShown(): boolean {
    return !viewport.compact && this.leftOpen;
  }

  /** The details panel is on screen. */
  get detailsShown(): boolean {
    return viewport.compact ? this.drawer === 'right' : this.rightOpen;
  }

  toggleLeft(): void {
    this.leftOpen = !this.leftOpen;
  }

  toggleRight(): void {
    if (viewport.compact) this.drawer = this.drawer === 'right' ? null : 'right';
    else this.rightOpen = !this.rightOpen;
  }

  /** Opens the agent's sheet over the page; a phone-sized window goes to its screen. */
  openAgent(fromKeyboard = false): void {
    if (viewport.compact) return this.go('agent');
    this.drawer = null;
    this.agentInstant = fromKeyboard;
    this.agentSheet = true;
  }

  closeAgent(): void {
    this.agentSheet = false;
  }

  /** The agent's conversation is on screen: its sheet, or its page. */
  get agentShown(): boolean {
    return this.agentSheet || this.place === 'agent';
  }

  /** Closes the open drawer. */
  closeDrawer(): void {
    this.drawer = null;
  }

  /** A place of the bar at the foot, or home in the sidebar: a move sideways, so the way back starts over. */
  go(place: Exclude<Place, 'view'>): void {
    this.drawer = null;
    this.#trail = [];
    this.#viewKey = null;
    this.place = place;
  }

  /** A tab came to the front (`key`). On a phone that is a step deeper, which back undoes. */
  entered(key: string | null): void {
    this.drawer = null;
    if (key === null) return;
    if (this.place === 'view' && this.#viewKey === key) return;
    if (viewport.compact) {
      this.#trail.push({ place: this.place, key: this.#viewKey });
      history.pushState({ otake: this.#trail.length }, '');
    }
    this.#viewKey = key;
    this.place = 'view';
  }

  /** The back arrow of a phone-sized window. */
  back(): void {
    if (this.#trail.length > 0) history.back();
    else this.go('files');
  }

  /** The tab to bring back to the front after a step back, if the step ends on one. */
  backKey = $state<{ key: string; seq: number } | null>(null);

  private stepBack(): void {
    const stop = this.#trail.pop();
    if (!stop) return;
    this.drawer = null;
    this.#viewKey = stop.key;
    this.place = stop.place;
    if (stop.place === 'view' && stop.key !== null) this.backKey = { key: stop.key, seq: ++this.#seq };
  }

  /** Opens the search dialog; a second call while it is open moves focus into its input. */
  focusSearch(): void {
    this.openDialog('search');
    this.searchFocusSeq++;
  }

  showTag(tag: string): void {
    this.openDialog('tags');
    this.tagRequest = { tag, seq: ++this.#seq };
  }

  /** Shows a file or folder in the sidebar tree, optionally expanding it or starting its rename. */
  revealInTree(path: string, options: { expand?: boolean; rename?: boolean } = {}): void {
    this.leftOpen = true;
    this.treeRequest = {
      path,
      expand: options.expand ?? false,
      rename: options.rename ?? false,
      seq: ++this.#seq,
    };
  }

  scrollTo(path: string, line: number): void {
    // The page is under the drawer the request came from.
    this.drawer = null;
    this.scrollRequest = { path, line, seq: ++this.#seq };
  }

  openDialog(name: DialogName): void {
    this.drawer = null;
    this.dialog = name;
  }

  /** Opens the settings dialog, on the section with id `section` (e.g. "sec-sync") when given. */
  openSettings(section: string | null = null): void {
    this.settingsSection = section;
    this.drawer = null;
    this.dialog = 'settings';
  }

  /** Opens a page view of a plugin in the main area: a move sideways, as a place of the bar is. */
  openPluginPage(plugin: string, view: string): void {
    this.pluginPage = { plugin, view };
    this.go('plugin');
  }

  /** Opens a file view of a plugin for one file, in a dialog. */
  openPluginFile(plugin: string, view: string, path: string): void {
    this.pluginFile = { plugin, view, path };
  }

  closePluginFile(): void {
    this.pluginFile = null;
  }

  closeDialog(): void {
    this.dialog = null;
  }
}

export const ui = new UiStore();
