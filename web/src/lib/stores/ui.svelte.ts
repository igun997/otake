import { readStorage, writeStorage } from '../storage';

export type LeftTab = 'files' | 'search' | 'tags';
export type DialogName = 'settings' | 'quick' | 'palette';
export type ViewMode = 'edit' | 'read';

const MODE_KEY = 'otake.mode';

export type ScrollRequest = { path: string; line: number; seq: number };
export type TagRequest = { tag: string; seq: number };

class UiStore {
  leftOpen = $state(true);
  rightOpen = $state(true);
  leftTab = $state<LeftTab>('files');
  mode = $state<ViewMode>(readStorage(MODE_KEY) === 'read' ? 'read' : 'edit');
  dialog = $state<DialogName | null>(null);
  /** Outline click: scroll the open note to a 1-based line. */
  scrollRequest = $state<ScrollRequest | null>(null);
  /** Note whose title should open in rename mode. */
  pendingRename = $state<string | null>(null);
  /** Tags tab: select a tag. */
  tagRequest = $state<TagRequest | null>(null);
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

  showLeft(tab: LeftTab): void {
    this.leftOpen = true;
    this.leftTab = tab;
  }

  focusSearch(): void {
    this.showLeft('search');
    this.searchFocusSeq++;
  }

  showTag(tag: string): void {
    this.showLeft('tags');
    this.tagRequest = { tag, seq: ++this.#seq };
  }

  scrollTo(path: string, line: number): void {
    this.scrollRequest = { path, line, seq: ++this.#seq };
  }

  openDialog(name: DialogName): void {
    this.dialog = name;
  }

  closeDialog(): void {
    this.dialog = null;
  }
}

export const ui = new UiStore();
