import { useState } from 'react'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'

export function RunsPage() {
  const [dark, setDark] = useState(() => window.matchMedia('(prefers-color-scheme: dark)').matches)

  return (
    <div className={dark ? 'dark' : undefined}>
      <div className="min-h-screen bg-background text-foreground">
        <header className="border-b">
          <div className="mx-auto flex max-w-5xl items-center justify-between gap-4 px-6 py-4">
            <span className="text-sm font-semibold">Adversary Studio</span>
            <Button variant="outline" size="sm" aria-pressed={dark} onClick={() => setDark(!dark)}>
              Dark mode
            </Button>
          </div>
        </header>
        <main className="mx-auto max-w-5xl px-6 py-12">
          <div className="mb-6 flex items-center gap-3">
            <h1 className="text-3xl font-semibold tracking-tight">Runs</h1>
            <Badge variant="secondary">Read-only</Badge>
          </div>
          <Card>
            <CardHeader>
              <CardTitle>Run artifacts</CardTitle>
            </CardHeader>
            <CardContent>
              <Table aria-label="Run artifacts">
                <TableHeader>
                  <TableRow>
                    <TableHead>Runner</TableHead>
                    <TableHead>Command</TableHead>
                    <TableHead>Commit</TableHead>
                    <TableHead>Status</TableHead>
                    <TableHead>Properties</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  <TableRow>
                    <TableCell
                      colSpan={5}
                      className="h-32 text-center whitespace-normal text-muted-foreground"
                    >
                      Artifact loading is pending.
                    </TableCell>
                  </TableRow>
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        </main>
      </div>
    </div>
  )
}
