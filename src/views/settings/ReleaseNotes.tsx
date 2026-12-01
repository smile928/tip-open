import type { ReactNode } from "react";
import { openReleaseLink } from "../../api";
import { parseNotes, type Block, type Inline } from "../../releaseNotes";

/** The release notes from the server, as Markdown, rendered as elements only. */
export function ReleaseNotes({ markdown }: { markdown: string }) {
  const blocks = parseNotes(markdown);
  if (blocks.length === 0) {
    return (
      <div className="release-notes">
        <p>修复了一些已知问题，优化了性能和稳定性。</p>
      </div>
    );
  }
  return <div className="release-notes">{blocks.map(block)}</div>;
}

function block(node: Block, key: number): ReactNode {
  switch (node.kind) {
    case "heading":
      return node.level === 3 ? <h3 key={key}>{inlines(node.content)}</h3> : <h4 key={key}>{inlines(node.content)}</h4>;
    case "para":
      return <p key={key}>{inlines(node.content)}</p>;
    case "quote":
      return <blockquote key={key}>{inlines(node.content)}</blockquote>;
    case "code":
      return (
        <pre key={key}>
          <code>{node.text}</code>
        </pre>
      );
    case "rule":
      return <hr key={key} />;
    case "list": {
      const items = node.items.map((item, index) => (
        <li key={index} data-depth={item.depth || undefined}>
          {inlines(item.content)}
        </li>
      ));
      return node.ordered ? (
        <ol key={key} start={node.start}>
          {items}
        </ol>
      ) : (
        <ul key={key}>{items}</ul>
      );
    }
  }
}

function inlines(nodes: Inline[]): ReactNode[] {
  return nodes.map((node, key) => {
    switch (node.kind) {
      case "text":
        return node.text;
      case "br":
        return <br key={key} />;
      case "code":
        return <code key={key}>{node.text}</code>;
      case "strong":
        return <strong key={key}>{inlines(node.children)}</strong>;
      case "em":
        return <em key={key}>{inlines(node.children)}</em>;
      case "del":
        return <del key={key}>{inlines(node.children)}</del>;
      case "link":
        return (
          <a
            key={key}
            href={node.href}
            title={node.href}
            onClick={(event) => {
              event.preventDefault();
              void openReleaseLink(node.href);
            }}
          >
            {inlines(node.children)}
          </a>
        );
    }
  });
}
