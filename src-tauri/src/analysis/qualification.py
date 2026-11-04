from pathlib import Path
import pandas as pd
import openpyxl
import docx
import pptx
import matplotlib.pyplot as plt
from reportlab.pdfgen import canvas

out = Path(output_dir)
frame = pd.DataFrame({"value": [2, 3]})
frame.to_csv(out / "data.csv", index=False)
frame.to_excel(out / "data.xlsx", index=False, engine="openpyxl")
plt.plot([2, 3])
plt.savefig(out / "chart.png")
plt.close()
document = docx.Document()
document.add_paragraph("Analysis")
document.save(out / "report.docx")
deck = pptx.Presentation()
deck.slides.add_slide(deck.slide_layouts[0])
deck.save(out / "slides.pptx")
pdf = canvas.Canvas(str(out / "report.pdf"))
pdf.drawString(72, 720, "Analysis")
pdf.save()
(out / "report.md").write_text("# Analysis", encoding="utf-8")
(out / "analysis.py").write_text("print(2 + 3)", encoding="utf-8")
