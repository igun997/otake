/**
 * Drawings a person makes on a frame of a video or on a picture an agent made, to show what is
 * wrong with it: an area around a part, an arrow from one place to another, a free line. Points
 * are fractions of the width and the height from the top left, so they mean the same on any size.
 */

export type Point = { x: number; y: number };
export type Kind = "area" | "arrow" | "line";
export type Drawing = {
  key: number;
  kind: Kind;
  points: Point[];
  note: string;
};

/** A request holds at most this many characters. */
const MOST_ASK = 2000;
export const MOST_DRAWINGS = 8;
export const MOST_NOTE = 160;

function distance(point: Point, from: Point, to: Point): number {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const length = dx * dx + dy * dy;
  if (length === 0) return Math.hypot(point.x - from.x, point.y - from.y);
  const along = Math.max(
    0,
    Math.min(1, ((point.x - from.x) * dx + (point.y - from.y) * dy) / length),
  );
  return Math.hypot(
    point.x - (from.x + along * dx),
    point.y - (from.y + along * dy),
  );
}

/** The first and the last point of a line. */
export function ends(points: Point[]): [Point, Point] {
  const first = points[0] ?? { x: 0, y: 0 };
  return [first, points[points.length - 1] ?? first];
}

/** The points of a line that keep its shape, leaving out those nearer to it than `tolerance`. */
function thinned(points: Point[], tolerance: number): Point[] {
  if (points.length < 3) return points;
  const [first, last] = ends(points);
  let far = 0;
  let at = 0;
  points.slice(1, -1).forEach((point, index) => {
    const away = distance(point, first, last);
    if (away > far) [far, at] = [away, index + 1];
  });
  if (far <= tolerance) return [first, last];
  return [
    ...thinned(points.slice(0, at + 1), tolerance).slice(0, -1),
    ...thinned(points.slice(at), tolerance),
  ];
}

/** A drawn line as at most `most` points that still follow it. */
export function simplified(points: Point[], most: number): Point[] {
  let tolerance = 0.004;
  let kept = thinned(points, tolerance);
  while (kept.length > most && tolerance < 1) {
    tolerance *= 1.6;
    kept = thinned(points, tolerance);
  }
  return kept;
}

/** What a finished stroke is as a drawing of its kind; nothing when it is too small to mean anything. */
export function finished(kind: Kind, stroke: Point[]): Point[] | null {
  if (stroke.length < 2) return null;
  const [first, last] = ends(stroke);
  const xs = stroke.map((point) => point.x);
  const ys = stroke.map((point) => point.y);
  const span = Math.max(
    Math.max(...xs) - Math.min(...xs),
    Math.max(...ys) - Math.min(...ys),
  );
  if (span < 0.015) return null;
  if (kind === "arrow") return [first, last];
  return simplified(stroke, kind === "area" ? 16 : 14);
}

const place = (point: Point): string =>
  `(${point.x.toFixed(2)},${point.y.toFixed(2)})`;

const NAMES: Record<Kind, string> = {
  area: "Area",
  arrow: "Arrow",
  line: "Line",
};

function request(
  path: string,
  time: number | null,
  drawings: Drawing[],
  most: number,
): string {
  const where =
    time === null ? `\`${path}\`` : `\`${path}\` at ${time.toFixed(2)} s`;
  const lines = drawings.map((drawing, index) => {
    const points =
      drawing.kind === "arrow"
        ? `from ${place(ends(drawing.points)[0])} to ${place(ends(drawing.points)[1])}`
        : simplified(drawing.points, most).map(place).join(" ");
    const note =
      drawing.note.trim() === "" ? "" : ` Note: ${drawing.note.trim()}`;
    return `${index + 1}. ${NAMES[drawing.kind]}: ${points}.${note}`;
  });
  return [
    `I drew on ${where}. Points are fractions of the width and the height from the top left.`,
    ...lines,
    "The frame with the drawings on it is attached.",
  ].join("\n");
}

/** The request an agent gets for the drawings: fewer points to a line when it would be too long. */
export function asked(
  path: string,
  time: number | null,
  drawings: Drawing[],
): string {
  for (const most of [16, 10, 6, 4]) {
    const text = request(path, time, drawings, most);
    if (text.length <= MOST_ASK) return text;
  }
  return request(path, time, drawings, 3).slice(0, MOST_ASK);
}

/** Draws the drawings on a canvas that holds the frame, each with its number. */
export function paint(
  context: CanvasRenderingContext2D,
  width: number,
  height: number,
  drawings: Drawing[],
): void {
  const stroke = Math.max(3, Math.round(Math.min(width, height) / 160));
  context.lineJoin = "round";
  context.lineCap = "round";
  drawings.forEach((drawing, index) => {
    const points = drawing.points.map((point) => ({
      x: point.x * width,
      y: point.y * height,
    }));
    const trace = (): void => {
      context.beginPath();
      points.forEach((point, at) =>
        at === 0
          ? context.moveTo(point.x, point.y)
          : context.lineTo(point.x, point.y),
      );
      if (drawing.kind === "area") context.closePath();
    };
    // A white edge under the colour keeps a drawing readable on any frame.
    for (const [color, wide] of [
      ["#ffffff", stroke * 2],
      ["#e11d48", stroke],
    ] as const) {
      context.strokeStyle = color;
      context.fillStyle = color;
      context.lineWidth = wide;
      trace();
      context.stroke();
      if (drawing.kind === "arrow") {
        const [from, to] = ends(points);
        const angle = Math.atan2(to.y - from.y, to.x - from.x);
        const head = stroke * 5 + (wide - stroke);
        context.beginPath();
        context.moveTo(
          to.x + Math.cos(angle) * head * 0.4,
          to.y + Math.sin(angle) * head * 0.4,
        );
        context.lineTo(
          to.x - head * Math.cos(angle - 0.5),
          to.y - head * Math.sin(angle - 0.5),
        );
        context.lineTo(
          to.x - head * Math.cos(angle + 0.5),
          to.y - head * Math.sin(angle + 0.5),
        );
        context.closePath();
        context.fill();
      }
    }
    const radius = stroke * 4;
    const [anchor] = ends(points);
    const x = Math.min(width - radius, Math.max(radius, anchor.x));
    const y = Math.min(height - radius, Math.max(radius, anchor.y));
    context.beginPath();
    context.arc(x, y, radius, 0, Math.PI * 2);
    context.fillStyle = "#e11d48";
    context.fill();
    context.lineWidth = Math.max(2, stroke / 2);
    context.strokeStyle = "#ffffff";
    context.stroke();
    context.fillStyle = "#ffffff";
    context.font = `700 ${Math.round(radius * 1.3)}px system-ui, sans-serif`;
    context.textAlign = "center";
    context.textBaseline = "middle";
    context.fillText(String(index + 1), x, y + 1);
  });
}
