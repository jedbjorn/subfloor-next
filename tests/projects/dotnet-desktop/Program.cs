using System;
using System.Windows.Forms;

class Example
{
    [STAThread]
    static void Main(string[] args)
    {
        if (args.Length != 0 && args[0] == "--check")
        {
            if (Caption(2, 3) != "Example total: 5") Environment.Exit(1);
            return;
        }

        using var form = new Form { Text = Caption(2, 3) };
        var button = new Button { Text = "Example action", AutoSize = true };
        button.Click += (_, _) => form.Text = Caption(3, 5);
        form.Controls.Add(button);
        Application.Run(form);
    }

    static string Caption(int left, int right) => $"Example total: {left + right}";
}
