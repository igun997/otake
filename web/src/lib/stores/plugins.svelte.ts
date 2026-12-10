import { workspacePlugins, type PluginViewPlace, type WorkspacePlugin } from '../api';

type PlacedView = { plugin: WorkspacePlugin; view: WorkspacePlugin['views'][number] };

/**
 * The plugins of the workspace on screen: switched on or not, their links and their views. The
 * `status` event reloads them. Views drawn in a place read `stamp`, which changes with every read, so
 * a live view draws again.
 */
class PluginsStore {
  items = $state.raw<WorkspacePlugin[]>([]);
  stamp = $state(0);
  /** Counts the reads; a read that is no longer the latest is dropped when it arrives. */
  #seq = 0;

  async load(): Promise<void> {
    const seq = ++this.#seq;
    const { plugins } = await workspacePlugins.list();
    if (seq !== this.#seq) return;
    this.items = plugins;
    this.stamp++;
  }

  /** The workspace on screen changed or closed: what was read for it is dropped. */
  reset(): void {
    this.#seq++;
    this.items = [];
    this.stamp++;
  }

  /** The view of a plugin, when the plugin is on and has it. */
  viewOf(plugin: string, view: string): WorkspacePlugin['views'][number] | undefined {
    return this.items.find((item) => item.id === plugin)?.views.find((item) => item.id === view);
  }

  /** The views of the plugins in a place, in plugin order. A plugin that is switched off has none. */
  inPlace(place: PluginViewPlace): PlacedView[] {
    return this.items.flatMap((plugin) =>
      plugin.views.filter((view) => view.place === place).map((view) => ({ plugin, view })),
    );
  }
}

export const pluginsStore = new PluginsStore();
