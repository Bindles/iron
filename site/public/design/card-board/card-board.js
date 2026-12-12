/**
 * Card Board System — framework-free renderer.
 *
 * createCardBoard(root, data) renders a hero, optional north stars, filters,
 * lanes and cards into root. The host applies class="cb-page" and loads
 * card-board.css. Every card is plain data; the renderer uses textContent.
 */

const DEFAULTS = {
  labels: {
    done: "Finished when",
    evidence: "Evidence",
    dep: "Depends on",
    showing: "Showing",
    of: "of",
    cards: "cards",
    shipped: "shipped",
    northstars: "What finished means",
    board: "Board lanes",
    filters: "Filter cards by stream",
    empty: "No cards in this lane for this filter."
  }
};

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function countFor(cards, stream) {
  return stream === "all" ? cards.length : cards.filter((card) => card.stream === stream).length;
}

export function createCardBoard(root, data) {
  if (!(root instanceof Element)) {
    throw new TypeError("createCardBoard: root must be a DOM Element");
  }
  if (!data || !Array.isArray(data.lanes) || !Array.isArray(data.cards)) {
    throw new TypeError("createCardBoard: data.lanes and data.cards must be arrays");
  }

  const uid = Math.random().toString(36).slice(2, 8);
  const labels = { ...DEFAULTS.labels, ...(data.labels || {}) };
  const meta = data.meta || {};
  const streams = Array.isArray(data.streams) ? data.streams : [];
  const cards = data.cards;
  const lanes = data.lanes;
  const streamLabel = new Map(streams.map((stream) => [stream.key, stream.label]));

  let activeFilter = "all";
  let fill;
  let track;
  let progressLabel;
  const filterButtons = new Map();

  const shell = el("div", "cb-shell");

  // Hero
  if (meta.title || meta.lede) {
    const hero = el("section", "cb-hero");

    if (meta.kicker || meta.date) {
      const kicker = el("p", "cb-kicker");
      if (meta.kicker) kicker.append(document.createTextNode(meta.kicker));
      if (meta.kicker && meta.date) kicker.append(el("span", "cb-sep", " · "));
      if (meta.date) kicker.append(el("span", "cb-date", meta.date));
      hero.append(kicker);
    }

    if (meta.title) {
      const title = el("h1", "cb-title", meta.title);
      title.id = `cb-title-${uid}`;
      hero.setAttribute("aria-labelledby", title.id);
      if (meta.titleEm) title.append(document.createTextNode(" "), el("em", "", meta.titleEm));
      hero.append(title);
    }

    if (meta.lede) hero.append(el("p", "cb-lede", meta.lede));

    const progress = el("div", "cb-progress");
    progress.setAttribute("aria-label", "Progress");
    track = el("div", "cb-progress-track");
    track.setAttribute("role", "progressbar");
    track.setAttribute("aria-valuemin", "0");
    track.setAttribute("aria-valuemax", "100");
    track.setAttribute("aria-valuenow", "0");
    track.setAttribute("aria-label", "Shipped cards");
    fill = el("div", "cb-progress-fill");
    track.append(fill);
    progressLabel = el("p", "cb-progress-label");
    progress.append(track, progressLabel);
    hero.append(progress);
    shell.append(hero);
  }

  // North stars
  if (Array.isArray(data.northstars) && data.northstars.length > 0) {
    const northstars = el("section", "cb-northstars");
    northstars.setAttribute("aria-label", labels.northstars);
    for (const star of data.northstars) {
      const article = el("article", "cb-northstar");
      if (star.stream) article.dataset.stream = star.stream;
      if (star.tag) article.append(el("span", "cb-tag", star.tag));
      if (star.title) article.append(el("h2", "", star.title));
      if (star.body) article.append(el("p", "", star.body));
      if (Array.isArray(star.chips) && star.chips.length > 0) {
        const chips = el("div", "cb-chips");
        for (const chip of star.chips) chips.append(el("span", "cb-chip", chip));
        article.append(chips);
      }
      northstars.append(article);
    }
    shell.append(northstars);
  }

  // Toolbar
  const toolbar = el("div", "cb-toolbar");
  const filters = el("div", "cb-filters");
  filters.setAttribute("role", "group");
  filters.setAttribute("aria-label", labels.filters);

  const makeFilter = (key, label) => {
    const button = el("button", "cb-filter");
    button.type = "button";
    button.dataset.filter = key;
    button.setAttribute("aria-pressed", String(key === activeFilter));
    button.append(document.createTextNode(label));
    const count = el("span", "cb-count");
    button.append(count);
    button.addEventListener("click", () => setFilter(key));
    filterButtons.set(key, { button, count });
    filters.append(button);
  };

  makeFilter("all", "All");
  for (const stream of streams) makeFilter(stream.key, stream.label);

  const showing = el("p", "cb-showing");
  showing.setAttribute("aria-live", "polite");
  toolbar.append(filters, showing);
  shell.append(toolbar);

  // Lanes
  const board = el("section", "cb-lanes");
  board.setAttribute("aria-label", labels.board);
  shell.append(board);

  // Footer
  if (data.footer) {
    const footer = el("footer", "cb-footer");
    if (data.footer.note) footer.append(el("p", "", data.footer.note));
    if (data.footer.legend) footer.append(el("p", "cb-mono", data.footer.legend));
    if (Array.isArray(data.footer.links) && data.footer.links.length > 0) {
      const links = el("p", "cb-mono");
      data.footer.links.forEach((link, index) => {
        if (index > 0) links.append(document.createTextNode(" · "));
        const anchor = el("a", "", link.label);
        anchor.href = link.href;
        links.append(anchor);
      });
      footer.append(links);
    }
    shell.append(footer);
  }

  root.replaceChildren(shell);

  function cardNode(card) {
    const article = el("article", "cb-card");
    article.setAttribute("aria-label", `${card.id || "Card"} ${card.title || ""}`.trim());

    const top = el("div", "cb-card-top");
    if (card.id) top.append(el("span", "cb-card-id", card.id));
    if (card.stream) {
      const badge = el("span", "cb-stream", streamLabel.get(card.stream) || card.stream);
      badge.dataset.stream = card.stream;
      top.append(badge);
    }
    if (card.effort) top.append(el("span", "cb-effort", `${card.effort} · effort`));
    article.append(top);

    if (card.title) article.append(el("h3", "", card.title));
    if (card.desc) article.append(el("p", "cb-card-desc", card.desc));

    if (card.done) {
      const done = el("p", "cb-done");
      done.append(el("span", "cb-label", labels.done), document.createTextNode(card.done));
      article.append(done);
    }

    if (card.evidence) {
      const evidence = el("p", "cb-evidence");
      evidence.append(el("span", "", labels.evidence), document.createTextNode(" " + card.evidence));
      article.append(evidence);
    }

    if (card.dep) {
      const dep = el("p", "cb-dep");
      dep.append(document.createTextNode(labels.dep + " "), el("span", "", card.dep));
      article.append(dep);
    }

    return article;
  }

  function render() {
    board.replaceChildren();
    const visible = cards.filter((card) => activeFilter === "all" || card.stream === activeFilter);
    const shippedVisible = visible.filter((card) => card.status === "shipped").length;

    for (const lane of lanes) {
      const laneCards = visible.filter((card) => card.status === lane.key);
      const section = el("section", "cb-lane");
      section.dataset.status = lane.key;
      const headingId = `cb-lane-${uid}-${lane.key}`;
      section.setAttribute("aria-labelledby", headingId);

      const head = el("div", "cb-lane-head");
      head.append(el("span", "cb-lane-dot"));

      const titles = el("div");
      const heading = el("h2", "cb-lane-title", lane.label);
      heading.id = headingId;
      titles.append(heading);
      if (lane.note) titles.append(el("p", "cb-lane-note", lane.note));
      head.append(titles);

      const count = el("span", "cb-lane-count", String(laneCards.length));
      count.setAttribute("aria-label", `${laneCards.length} ${laneCards.length === 1 ? "card" : "cards"}`);
      head.append(count);
      section.append(head);

      const body = el("div", "cb-lane-body");
      if (laneCards.length === 0) {
        body.append(el("p", "cb-empty", lane.empty || labels.empty));
      } else {
        for (const card of laneCards) body.append(cardNode(card));
      }
      section.append(body);
      board.append(section);
    }

    for (const [key, entry] of filterButtons) {
      entry.count.textContent = String(countFor(cards, key));
      entry.button.setAttribute("aria-pressed", String(key === activeFilter));
    }

    showing.replaceChildren();
    showing.append(
      document.createTextNode(`${labels.showing} `),
      el("strong", "", String(visible.length)),
      document.createTextNode(` ${labels.of} ${cards.length} ${labels.cards}`)
    );

    if (fill && track && progressLabel) {
      const percent = Math.round((shippedVisible / Math.max(visible.length, 1)) * 100);
      fill.style.width = `${percent}%`;
      track.setAttribute("aria-valuenow", String(percent));
      progressLabel.replaceChildren();
      progressLabel.append(
        el("strong", "", String(shippedVisible)),
        document.createTextNode(` ${labels.of} ${visible.length} ${labels.shipped} · ${percent}%`)
      );
    }
  }

  function setFilter(key) {
    if (key !== "all" && !streams.some((stream) => stream.key === key)) return;
    activeFilter = key;
    render();
  }

  render();

  return {
    render,
    setFilter,
    get filter() {
      return activeFilter;
    }
  };
}
