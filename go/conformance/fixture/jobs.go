package fixture

import "sort"

// JobsRun marks every queued jobs row performed in id ascending order,
// increments attempts and stamps updated_at from the test clock.
func (f *Fixture) JobsRun() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	table, err := tableByName("jobs")
	if err != nil {
		return 0
	}
	queued := make([]map[string]any, 0)
	for _, row := range f.data[table.Name] {
		status, _ := row["status"].(string)
		if status == "queued" {
			queued = append(queued, row)
		}
	}
	sort.SliceStable(queued, func(left, right int) bool {
		leftID, _ := decodeNumber(queued[left]["id"])
		rightID, _ := decodeNumber(queued[right]["id"])
		return leftID < rightID
	})
	now := FormatUTC(f.clock)
	for _, row := range queued {
		attempts, _ := decodeNumber(row["attempts"])
		row["status"] = "performed"
		row["attempts"] = attempts + 1
		row["updated_at"] = now
	}
	return len(queued)
}

// JobsState splits jobs into queued and performed rows, each ordered by id.
func (f *Fixture) JobsState() map[string]any {
	f.mu.Lock()
	defer f.mu.Unlock()
	table, err := tableByName("jobs")
	if err != nil {
		return map[string]any{"enqueued": []map[string]any{}, "performed": []map[string]any{}}
	}
	enqueued := []map[string]any{}
	performed := []map[string]any{}
	for _, row := range f.data[table.Name] {
		status, _ := row["status"].(string)
		switch status {
		case "queued":
			enqueued = append(enqueued, cloneRow(row))
		case "performed":
			performed = append(performed, cloneRow(row))
		}
	}
	sortRows(table, enqueued, nil)
	sortRows(table, performed, nil)
	return map[string]any{"enqueued": enqueued, "performed": performed}
}
