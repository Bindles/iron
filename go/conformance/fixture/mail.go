package fixture

import (
	"context"
	"sort"

	"github.com/Bindles/iron/go/auth"
)

// fixtureMailer records auth mail in the fixture mails table, matching the
// iron fixture's mailbox so shared auth cases can capture one-time links.
type fixtureMailer struct {
	fixture *Fixture
}

func (m *fixtureMailer) Deliver(_ context.Context, email auth.Email) error {
	m.fixture.mu.Lock()
	defer m.fixture.mu.Unlock()
	table, err := tableByName("mails")
	if err != nil {
		return err
	}
	m.fixture.insertRowLocked(table, map[string]any{
		"from_address": "noreply@example.com",
		"to_address":   email.To,
		"subject":      email.Subject,
		"body":         email.Body,
		"created_at":   FormatUTC(m.fixture.clock),
	})
	return nil
}

func (f *Fixture) mailRows() []map[string]any {
	f.mu.Lock()
	defer f.mu.Unlock()
	table, err := tableByName("mails")
	if err != nil {
		return []map[string]any{}
	}
	rows := append([]map[string]any(nil), f.rowsLocked(table)...)
	sort.SliceStable(rows, func(left, right int) bool {
		leftID, _ := decodeNumber(rows[left]["id"])
		rightID, _ := decodeNumber(rows[right]["id"])
		return leftID < rightID
	})
	if rows == nil {
		return []map[string]any{}
	}
	return rows
}

func (f *Fixture) clearMail() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	table, err := tableByName("mails")
	if err != nil {
		return 0
	}
	cleared := len(f.data[table.Name])
	f.data[table.Name] = nil
	return cleared
}
