import { readStorage, writeStorage } from '../storage';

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

const MODE_KEY = 'otake.mode';

export type ScrollRequest = { path: string; line: number; seq: number };
export type TagRequest = { tag: string; seq: number };
/** Sidebar tree: show a file or folder; `expand` opens a folder, `rename` starts its inline rename. */
export type TreeRequest = { path: string; expand: boolean; rename: boolean; seq: number };

class UiStore {
  leftOpen = $state(true);
  /** The right panel opens by default only where the note keeps room beside it. */
  rightOpen = $state(typeof window === 'undefined' || window.innerWidth >= 1100);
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
  /** Path of the note whose body should take focus: a new note, or a title finished in Editing mode. */
  editorFocusPath = $state<string | null>(null);

  #seq = 0;

  setMode(mode: ViewMode): void {
    this.mode = mode;
    writeStorage(MODE_KEY, mode);
  }

  toggleMode(): void {
    this.setMode(this.mode === 'edit' ? 'read' : 'edit');
  }

  toggleLeft(): void {
    this.leftOpen = !this.leftOpen;
  }

  toggleRight(): void {
    this.rightOpen = !this.rightOpen;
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
    this.scrollRequest = { path, line, seq: ++this.#seq };
  }

  openDialog(name: DialogName): void {
    this.dialog = name;
  }

  /** Opens the settings dialog, on the section with id `section` (e.g. "sec-sync") when given. */
  openSettings(section: string | null = null): void {
    this.settingsSection = section;
    this.dialog = 'settings';
  }

  closeDialog(): void {
    this.dialog = null;
  }
}

export const ui = new UiStore();
