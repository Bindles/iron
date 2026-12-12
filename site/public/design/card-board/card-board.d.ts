export interface CardBoardMeta {
  title?: string;
  titleEm?: string;
  kicker?: string;
  date?: string;
  lede?: string;
}

export interface CardBoardStream {
  key: string;
  label: string;
}

export interface CardBoardLane {
  key: string;
  label: string;
  note?: string;
  empty?: string;
}

export interface CardBoardCard {
  id?: string;
  stream: string;
  status: string;
  effort?: string;
  title: string;
  desc?: string;
  done?: string;
  evidence?: string;
  dep?: string;
}

export interface CardBoardNorthstar {
  stream?: string;
  tag?: string;
  title?: string;
  body?: string;
  chips?: string[];
}

export interface CardBoardFooter {
  note?: string;
  legend?: string;
  links?: Array<{ href: string; label: string }>;
}

export interface CardBoardLabels {
  done?: string;
  evidence?: string;
  dep?: string;
  showing?: string;
  of?: string;
  cards?: string;
  shipped?: string;
  northstars?: string;
  board?: string;
  filters?: string;
  empty?: string;
}

export interface CardBoardData {
  meta?: CardBoardMeta;
  northstars?: CardBoardNorthstar[];
  lanes: CardBoardLane[];
  streams?: CardBoardStream[];
  cards: CardBoardCard[];
  footer?: CardBoardFooter;
  labels?: CardBoardLabels;
}

export interface CardBoardController {
  render(): void;
  setFilter(key: string): void;
  readonly filter: string;
}

export function createCardBoard(root: Element, data: CardBoardData): CardBoardController;
