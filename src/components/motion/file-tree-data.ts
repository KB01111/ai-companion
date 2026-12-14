/** Turns slash-separated paths into the nested folders and files the FileTree shows. */
export interface TreeNode {
  /** The full path, unique in the tree. */
  id: string;
  name: string;
  /** Present on folders. */
  children?: TreeNode[];
}

/** Folders first, then files, each alphabetically, the way file explorers list them. */
export function buildTree(paths: readonly string[]): TreeNode[] {
  const root: TreeNode = { id: "", name: "", children: [] };
  for (const path of paths) {
    const parts = path.split(/[\\/]/).filter(Boolean);
    let node = root;
    parts.forEach((part, index) => {
      const id = parts.slice(0, index + 1).join("/");
      const leaf = index === parts.length - 1;
      node.children ??= [];
      let next = node.children.find((child) => child.name === part && !!child.children === !leaf);
      if (!next) {
        next = leaf ? { id: path, name: part } : { id: `${id}/`, name: part, children: [] };
        node.children.push(next);
      }
      node = next;
    });
  }
  const sort = (nodes: TreeNode[]): TreeNode[] =>
    nodes
      .map((node) => (node.children ? { ...node, children: sort(node.children) } : node))
      .sort(
        (a, b) =>
          Number(!a.children) - Number(!b.children) ||
          a.name.localeCompare(b.name, undefined, { numeric: true }),
      );
  return sort(root.children ?? []);
}

export function folderIds(nodes: readonly TreeNode[]): string[] {
  return nodes.flatMap((node) => (node.children ? [node.id, ...folderIds(node.children)] : []));
}
